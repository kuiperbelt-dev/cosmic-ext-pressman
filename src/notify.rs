//! Which notifications are due. Only the applet asks.
//!
//! Each is said once, whatever runs: a [`Teller`] says nothing unless it holds the lock in the
//! state folder, so of several applets (one for each panel) one speaks; and what has been said
//! is written there before it is said, so that a restarted applet does not say it again.
//!
//! - Trouble of a printer that has one of this user's jobs waiting: once until the printer is
//!   free of trouble.
//! - A batch, which is this user's jobs on a printer from the first until none is waiting or
//!   printing: once, if one of them was printed. Held and stopped jobs are not waited for.
//! - A job of this user's that stopped or was given up: once.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File, OpenOptions};
use std::io;
use std::path::PathBuf;

use print_queue_core::words::{Trouble, job_title, printer_trouble};
use print_queue_core::{Job, JobState, Printer, Snapshot};
use serde::{Deserialize, Serialize};

use crate::clock;

const LOCK: &str = "notify.lock";
const MEMORY: &str = "notified.json";
/// A batch that ended longer ago than this, in seconds, is not news.
const STALE: i64 = 600;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Note {
    Trouble {
        printer: String,
        /// The name to show.
        title: String,
        trouble: Trouble,
    },
    Finished {
        printer: String,
        title: String,
    },
    Failed {
        printer: String,
        title: String,
        job: String,
    },
}

fn failed(printer: &Printer, job: &Job) -> Note {
    Note::Failed {
        printer: printer.name.clone(),
        title: printer.title.clone(),
        job: job_title(job).into(),
    }
}

/// A job's number and when it was made, which tell it from a later one with the same number.
type Sent = (i32, i64);

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
struct Memory {
    /// By printer: the troubles said since it was last free of them.
    troubles: BTreeMap<String, BTreeSet<String>>,
    /// By printer: the jobs of the batch under way.
    batches: BTreeMap<String, BTreeSet<Sent>>,
    /// The stopped jobs that have been told.
    stopped: BTreeSet<Sent>,
}

fn sent(job: &Job) -> Sent {
    (job.id, job.created.unwrap_or(0))
}

fn active<'a>(snapshot: &'a Snapshot, printer: &'a Printer) -> impl Iterator<Item = &'a Job> {
    snapshot.jobs.iter().filter(move |j| {
        j.mine
            && j.printer == printer.name
            && matches!(j.state, JobState::Pending | JobState::Processing)
    })
}

impl Memory {
    /// Takes in a reading. Gives the troubles to say, and the printers whose batch ended.
    fn observe<'a>(&mut self, snapshot: &'a Snapshot) -> (Vec<Note>, Vec<&'a Printer>) {
        let there = |name: &String| snapshot.printers.iter().any(|p| &p.name == name);
        self.troubles.retain(|name, _| there(name));
        self.batches.retain(|name, _| there(name));
        let stopped = |j: &&Job| j.mine && j.state == JobState::Stopped;
        // A job that is tried again and stops again is told again.
        let still: BTreeSet<Sent> = snapshot.jobs.iter().filter(stopped).map(sent).collect();
        self.stopped.retain(|job| still.contains(job));
        let (mut notes, mut ended) = (Vec::new(), Vec::new());
        for printer in &snapshot.printers {
            let jobs: BTreeSet<Sent> = active(snapshot, printer).map(sent).collect();
            match printer_trouble(printer) {
                // Trying again: what was said still stands.
                None if printer.connecting => {}
                None => {
                    self.troubles.remove(&printer.name);
                }
                Some(t) if !jobs.is_empty() => {
                    let said = self.troubles.entry(printer.name.clone()).or_default();
                    if said.insert(t.text().into()) {
                        notes.push(Note::Trouble {
                            printer: printer.name.clone(),
                            title: printer.title.clone(),
                            trouble: t,
                        });
                    }
                }
                Some(_) => {}
            }
            let there = snapshot.jobs.iter().filter(stopped);
            for job in there.filter(|j| j.printer == printer.name) {
                if self.stopped.insert(sent(job)) {
                    notes.push(failed(printer, job));
                }
            }
            if !jobs.is_empty() {
                let batch = self.batches.entry(printer.name.clone()).or_default();
                batch.extend(jobs);
            } else if self.batches.contains_key(&printer.name) {
                ended.push(printer);
            }
        }
        (notes, ended)
    }

    /// Closes the batch of `printer`, given the finished jobs.
    fn close(&mut self, printer: &Printer, finished: &[Job], now: i64) -> Vec<Note> {
        let Some(batch) = self.batches.remove(&printer.name) else {
            return Vec::new();
        };
        let ended = |state| {
            finished.iter().filter(move |j| {
                j.state == state && j.completed.is_some_and(|at| now - at <= STALE)
            })
        };
        let in_batch = |j: &&Job| batch.contains(&sent(j));
        let mut notes: Vec<Note> = ended(JobState::Aborted)
            .filter(in_batch)
            .map(|job| failed(printer, job))
            .collect();
        if ended(JobState::Completed).any(|j| in_batch(&j)) {
            notes.push(Note::Finished {
                printer: printer.name.clone(),
                title: printer.title.clone(),
            });
        }
        notes
    }
}

pub struct Teller {
    folder: PathBuf,
    /// Held for as long as this one speaks.
    lock: Option<File>,
    memory: Memory,
}

impl Teller {
    /// `folder` is where the lock and the memory are kept.
    pub fn new(folder: impl Into<PathBuf>) -> Teller {
        Teller {
            folder: folder.into(),
            lock: None,
            memory: Memory::default(),
        }
    }

    /// Whether this one speaks. What an earlier speaker had said is read when it starts to.
    fn speaks(&mut self) -> io::Result<bool> {
        if self.lock.is_some() {
            return Ok(true);
        }
        fs::create_dir_all(&self.folder)?;
        let file = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .open(self.folder.join(LOCK))?;
        match file.try_lock() {
            Ok(()) => {}
            Err(fs::TryLockError::WouldBlock) => return Ok(false),
            Err(fs::TryLockError::Error(e)) => return Err(e),
        }
        self.memory = fs::read(self.folder.join(MEMORY))
            .ok()
            .and_then(|text| serde_json::from_slice(&text).ok())
            .unwrap_or_default();
        self.lock = Some(file);
        Ok(true)
    }

    fn save(&self) -> io::Result<()> {
        let part = self.folder.join(format!("{MEMORY}.part"));
        fs::write(&part, serde_json::to_vec(&self.memory)?)?;
        fs::rename(part, self.folder.join(MEMORY))
    }

    /// The notifications due on this reading, at `now` (seconds since 1970). `finished` reads
    /// the finished jobs; a batch whose end cannot be read is kept for the next time.
    pub fn look(
        &mut self,
        snapshot: &Snapshot,
        now: i64,
        finished: impl FnOnce() -> Option<Vec<Job>>,
    ) -> Vec<Note> {
        match self.speaks() {
            Ok(true) => {}
            Ok(false) => return Vec::new(),
            Err(e) => {
                say!("{} notifications are off: {}", clock(), e.kind());
                return Vec::new();
            }
        }
        let before = self.memory.clone();
        let (mut notes, ended) = self.memory.observe(snapshot);
        if !ended.is_empty()
            && let Some(finished) = finished()
        {
            for printer in ended {
                notes.extend(self.memory.close(printer, &finished, now));
            }
        }
        if self.memory != before
            && let Err(e) = self.save()
        {
            // Unwritten, it could be said again.
            say!("{} a notification was not sent: {}", clock(), e.kind());
            return Vec::new();
        }
        notes
    }
}

impl Drop for Teller {
    fn drop(&mut self) {
        // Closing alone keeps the lock while a program being started has a copy of the file.
        if let Some(lock) = &self.lock {
            let _ = lock.unlock();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::tests::{ALL, job, printer};

    const NOW: i64 = 1_000_000;

    fn mine(id: i32, printer: &str, state: JobState) -> Job {
        Job {
            mine: true,
            created: Some(i64::from(id)),
            ..job(id, printer, state)
        }
    }

    fn done(id: i32, state: JobState, ago: i64) -> Job {
        Job {
            completed: Some(NOW - ago),
            ..mine(id, "attic", state)
        }
    }

    fn reading(reasons: &[&str], jobs: Vec<Job>) -> Snapshot {
        let mut attic = printer("attic", ALL);
        attic.reasons = reasons.iter().map(|r| r.to_string()).collect();
        Snapshot {
            printers: vec![attic],
            jobs,
        }
    }

    fn look(teller: &mut Teller, snapshot: &Snapshot, finished: &[Job]) -> Vec<Note> {
        teller.look(snapshot, NOW, || Some(finished.to_vec()))
    }

    fn trouble_note(trouble: Trouble) -> Note {
        Note::Trouble {
            printer: "attic".into(),
            title: "attic".into(),
            trouble,
        }
    }

    fn finished_note() -> Note {
        Note::Finished {
            printer: "attic".into(),
            title: "attic".into(),
        }
    }

    #[test]
    fn a_batch_is_told_once_when_the_last_job_is_through() {
        let folder = tempfile::tempdir().unwrap();
        let mut teller = Teller::new(folder.path());
        let two = reading(
            &[],
            vec![
                mine(1, "attic", JobState::Processing),
                mine(2, "attic", JobState::Pending),
            ],
        );
        assert_eq!(look(&mut teller, &two, &[]), []);
        let one = reading(&[], vec![mine(2, "attic", JobState::Processing)]);
        let first = [done(1, JobState::Completed, 5)];
        assert_eq!(look(&mut teller, &one, &first), []);
        let both = [
            done(1, JobState::Completed, 9),
            done(2, JobState::Completed, 1),
        ];
        let none = reading(&[], vec![]);
        assert_eq!(look(&mut teller, &none, &both), [finished_note()]);
        assert_eq!(look(&mut teller, &none, &both), []);
        // One the server gave up on is not "finished".
        let third = reading(&[], vec![mine(3, "attic", JobState::Pending)]);
        look(&mut teller, &third, &[]);
        let gave_up = [done(3, JobState::Aborted, 1)];
        assert_eq!(look(&mut teller, &none, &gave_up), [failed_note(3)]);
    }

    #[test]
    fn a_batch_of_which_nothing_was_printed_is_not_told() {
        let cases = [
            done(1, JobState::Canceled, 1),
            done(1, JobState::Completed, STALE + 1),
            // Another job under the same number.
            Job {
                created: Some(77),
                ..done(1, JobState::Completed, 1)
            },
        ];
        for ending in cases {
            let folder = tempfile::tempdir().unwrap();
            let mut teller = Teller::new(folder.path());
            let one = reading(&[], vec![mine(1, "attic", JobState::Pending)]);
            look(&mut teller, &one, &[]);
            let none = reading(&[], vec![]);
            assert_eq!(look(&mut teller, &none, std::slice::from_ref(&ending)), []);
        }
    }

    fn failed_note(id: i32) -> Note {
        Note::Failed {
            printer: "attic".into(),
            title: "attic".into(),
            job: format!("{id}.pdf"),
        }
    }

    #[test]
    fn a_stopped_job_is_told_once_and_is_in_no_batch() {
        let folder = tempfile::tempdir().unwrap();
        let mut teller = Teller::new(folder.path());
        let jobs = |first| {
            vec![
                mine(1, "attic", first),
                mine(2, "attic", JobState::Processing),
            ]
        };
        look(&mut teller, &reading(&[], jobs(JobState::Processing)), &[]);
        let stopped = reading(&[], jobs(JobState::Stopped));
        assert_eq!(look(&mut teller, &stopped, &[]), [failed_note(1)]);
        assert_eq!(look(&mut teller, &stopped, &[]), []);
        // The other one is through: its batch ends although the stopped job is still there.
        let left = reading(&[], vec![mine(1, "attic", JobState::Stopped)]);
        let finished = [done(2, JobState::Completed, 1)];
        assert_eq!(look(&mut teller, &left, &finished), [finished_note()]);
        // Tried again, and it fails again.
        look(
            &mut teller,
            &reading(&[], vec![mine(1, "attic", JobState::Pending)]),
            &[],
        );
        assert_eq!(look(&mut teller, &left, &[]), [failed_note(1)]);
    }

    #[test]
    fn trouble_is_told_once_until_the_printer_is_free_of_it() {
        let folder = tempfile::tempdir().unwrap();
        let mut teller = Teller::new(folder.path());
        let job = || vec![mine(1, "attic", JobState::Processing)];
        let empty = reading(&["media-empty-error"], job());
        assert_eq!(
            look(&mut teller, &empty, &[]),
            [trouble_note(Trouble::OutOfPaper)]
        );
        assert_eq!(look(&mut teller, &empty, &[]), []);
        let jam = reading(&["media-jam-error"], job());
        assert_eq!(
            look(&mut teller, &jam, &[]),
            [trouble_note(Trouble::PaperJam)]
        );
        assert_eq!(look(&mut teller, &empty, &[]), []);
        assert_eq!(look(&mut teller, &reading(&[], job()), &[]), []);
        assert_eq!(
            look(&mut teller, &empty, &[]),
            [trouble_note(Trouble::OutOfPaper)]
        );
        // With nothing to print there is nothing to tell.
        let folder = tempfile::tempdir().unwrap();
        let idle = reading(&["media-empty-error"], vec![]);
        assert_eq!(look(&mut Teller::new(folder.path()), &idle, &[]), []);
    }

    #[test]
    fn one_of_two_speaks_and_the_next_repeats_nothing() {
        let folder = tempfile::tempdir().unwrap();
        let mut first = Teller::new(folder.path());
        let mut second = Teller::new(folder.path());
        let empty = reading(
            &["media-empty-error"],
            vec![mine(1, "attic", JobState::Processing)],
        );
        assert_eq!(look(&mut first, &empty, &[]).len(), 1);
        assert_eq!(look(&mut second, &empty, &[]), []);
        drop(first);
        assert_eq!(look(&mut second, &empty, &[]), []);
        // And what was under way is finished by the one that took over.
        let finished = [done(1, JobState::Completed, 1)];
        let none = reading(&[], vec![]);
        assert_eq!(look(&mut second, &none, &finished), [finished_note()]);
        drop(second);
        assert_eq!(look(&mut Teller::new(folder.path()), &none, &finished), []);
    }
}

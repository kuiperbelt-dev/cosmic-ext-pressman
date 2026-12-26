//! Which notifications are due. Only the applet asks.
//!
//! Each is said once, whatever runs: a [`Teller`] says nothing unless it holds the lock in the
//! state folder, so of several applets (one for each panel) one speaks; and what has been said
//! is written there before it is said, so that a restarted applet does not say it again.
//!
//! - Trouble of a printer that has one of this user's jobs waiting: once until the printer is
//!   free of trouble.
//! - A batch, which is this user's jobs on a printer from the first until none is waiting or
//!   printing: once, if one of them was printed. Held jobs are not waited for.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File, OpenOptions};
use std::io;
use std::path::PathBuf;

use print_queue_core::words::{Trouble, trouble};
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
}

fn sent(job: &Job) -> Sent {
    (job.id, job.created.unwrap_or(0))
}

fn active<'a>(snapshot: &'a Snapshot, printer: &'a Printer) -> impl Iterator<Item = &'a Job> {
    snapshot.jobs.iter().filter(move |j| {
        j.mine
            && j.printer == printer.name
            && matches!(
                j.state,
                JobState::Pending | JobState::Processing | JobState::Stopped
            )
    })
}

impl Memory {
    /// Takes in a reading. Gives the troubles to say, and the printers whose batch ended.
    fn observe<'a>(&mut self, snapshot: &'a Snapshot) -> (Vec<Note>, Vec<&'a Printer>) {
        let there = |name: &String| snapshot.printers.iter().any(|p| &p.name == name);
        self.troubles.retain(|name, _| there(name));
        self.batches.retain(|name, _| there(name));
        let (mut notes, mut ended) = (Vec::new(), Vec::new());
        for printer in &snapshot.printers {
            let jobs: BTreeSet<Sent> = active(snapshot, printer).map(sent).collect();
            match trouble(&printer.reasons) {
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
    fn close(&mut self, printer: &Printer, finished: &[Job], now: i64) -> Option<Note> {
        let batch = self.batches.remove(&printer.name)?;
        let printed = finished.iter().any(|j| {
            j.state == JobState::Completed
                && batch.contains(&sent(j))
                && j.completed.is_some_and(|at| now - at <= STALE)
        });
        printed.then(|| Note::Finished {
            printer: printer.name.clone(),
            title: printer.title.clone(),
        })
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
    }

    #[test]
    fn a_batch_of_which_nothing_was_printed_is_not_told() {
        let cases = [
            done(1, JobState::Canceled, 1),
            done(1, JobState::Aborted, 1),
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

    #[test]
    fn other_peoples_jobs_and_held_ones_are_no_batch() {
        let folder = tempfile::tempdir().unwrap();
        let mut teller = Teller::new(folder.path());
        let theirs = Job {
            mine: false,
            ..mine(1, "attic", JobState::Processing)
        };
        look(
            &mut teller,
            &reading(&["media-jam-error"], vec![theirs]),
            &[],
        );
        let finished = [done(1, JobState::Completed, 1)];
        assert_eq!(look(&mut teller, &reading(&[], vec![]), &finished), []);
        let held = reading(&[], vec![mine(2, "attic", JobState::Held)]);
        look(
            &mut teller,
            &reading(&[], vec![mine(1, "attic", JobState::Processing)]),
            &[],
        );
        assert_eq!(look(&mut teller, &held, &finished), [finished_note()]);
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

    /// A program being started holds a copy of every open file until it runs.
    #[test]
    fn the_next_speaks_although_a_copy_of_the_lock_is_still_open() {
        let folder = tempfile::tempdir().unwrap();
        let mut first = Teller::new(folder.path());
        assert!(first.speaks().unwrap());
        let _copy = first.lock.as_ref().unwrap().try_clone().unwrap();
        drop(first);
        assert!(Teller::new(folder.path()).speaks().unwrap());
    }

    #[test]
    fn an_end_that_cannot_be_read_waits() {
        let folder = tempfile::tempdir().unwrap();
        let mut teller = Teller::new(folder.path());
        look(
            &mut teller,
            &reading(&[], vec![mine(1, "attic", JobState::Pending)]),
            &[],
        );
        let none = reading(&[], vec![]);
        assert_eq!(teller.look(&none, NOW, || None), []);
        let finished = [done(1, JobState::Completed, 1)];
        assert_eq!(look(&mut teller, &none, &finished), [finished_note()]);
    }
}

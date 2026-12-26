//! Deleting with Undo. A job being deleted is held, and canceled once Undo is gone. What is
//! under way is noted in a file first, locked while its owner lives, so that a crash cannot
//! leave a job held for good: the next start finishes what the note says.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use crate::client::Client;
use crate::error::Error;
use crate::model::JobState;

/// The folder of notes.
#[derive(Debug, Clone)]
pub struct Journal(PathBuf);

impl Journal {
    pub fn new(folder: impl Into<PathBuf>) -> Journal {
        Journal(folder.into())
    }

    /// Where the notes are.
    pub fn folder(&self) -> &Path {
        &self.0
    }

    /// Under `XDG_STATE_HOME`, else `~/.local/state`.
    pub fn for_user() -> Option<Journal> {
        let absolute = |v: &str| {
            std::env::var_os(v)
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
        };
        let state = absolute("XDG_STATE_HOME")
            .or_else(|| absolute("HOME").map(|h| h.join(".local/state")))?;
        Some(Journal(state.join("cosmic-ext-print-queue/deleting")))
    }

    fn notes(&self) -> io::Result<Vec<PathBuf>> {
        match fs::read_dir(&self.0) {
            Ok(entries) => entries.map(|e| e.map(|e| e.path())).collect(),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
            Err(e) => Err(e),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Note {
    server: String,
    job: i32,
    printer: String,
    /// With the number, tells the job from a later one that got the same number.
    created: i64,
    /// Undo was asked for, but has not happened yet.
    release: bool,
}

impl Note {
    fn encode(&self) -> String {
        format!(
            "{}\n{}\n{}\n{}\n{}\nend\n",
            self.server,
            self.job,
            self.printer,
            self.created,
            if self.release { "release" } else { "cancel" }
        )
    }

    /// `None` for a note that was not written out in full.
    fn decode(text: &str) -> Option<Note> {
        let mut lines = text.lines();
        let note = Note {
            server: lines.next()?.into(),
            job: lines.next()?.parse().ok()?,
            printer: lines.next()?.into(),
            created: lines.next()?.parse().ok()?,
            release: match lines.next()? {
                "release" => true,
                "cancel" => false,
                _ => return None,
            },
        };
        (lines.next() == Some("end")).then_some(note)
    }
}

/// A note on disk, locked by this process.
struct Held {
    note: Note,
    path: PathBuf,
    file: File,
}

impl Held {
    fn write(&mut self) -> io::Result<()> {
        self.file.set_len(0)?;
        self.file.rewind()?;
        self.file.write_all(self.note.encode().as_bytes())?;
        self.file.sync_data()
    }

    fn remove(self) {
        // A note that stays behind asks for nothing that has not been done.
        let _ = fs::remove_file(&self.path);
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        // Closing alone leaves the lock with any program being started at this moment, until
        // that program's own image takes over.
        let _ = self.file.unlock();
    }
}

/// Locks the file at `path`, creating it if `create`. `None` when another owner has it.
fn lock(path: &Path, create: bool) -> io::Result<Option<File>> {
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(create)
        .mode(0o600)
        .open(path)?;
    match file.try_lock() {
        Ok(()) => Ok(Some(file)),
        Err(fs::TryLockError::WouldBlock) => Ok(None),
        Err(fs::TryLockError::Error(e)) => Err(e),
    }
}

/// Does what the note asks, if the job is still the one noted and still held.
fn settle(client: &Client, note: &Note) -> Result<bool, Error> {
    let job = match client.job(note.job) {
        Ok(job) => job,
        Err(Error::NotFound) => return Ok(false),
        Err(e) => return Err(e),
    };
    let same = job.created.unwrap_or(0) == note.created && job.printer == note.printer;
    // A job released elsewhere in the meantime is wanted after all.
    if !same || job.state != JobState::Held {
        return Ok(false);
    }
    if note.release {
        client.release(note.job)?;
    } else {
        client.cancel(note.job)?;
    }
    Ok(true)
}

/// Whether trying again later could work out differently.
fn worth_retrying(error: &Error) -> bool {
    !matches!(
        error,
        Error::NotAllowed | Error::NotPossible | Error::NotFound
    )
}

fn finish(client: &Client, held: Held) -> Result<bool, Error> {
    let result = settle(client, &held.note);
    if !result.as_ref().is_err_and(worth_retrying) {
        held.remove();
    }
    result
}

/// A deletion that can still be undone. Dropping it leaves the note for [`Client::recover`].
#[must_use]
pub struct Deletion {
    held: Held,
    /// The job was held before, and Undo leaves it that way.
    was_held: bool,
    was_printing: bool,
}

impl Deletion {
    pub fn job_id(&self) -> i32 {
        self.held.note.job
    }

    /// The job was on the printer: taking the deletion back prints it from page 1 again.
    pub fn was_printing(&self) -> bool {
        self.was_printing
    }

    pub fn undo(mut self, client: &Client) -> Result<(), Error> {
        if self.was_held {
            self.held.remove();
            return Ok(());
        }
        self.held.note.release = true;
        self.held.write().map_err(Error::Journal)?;
        finish(client, self.held).map(drop)
    }

    /// Cancels the job: Undo is no longer on offer.
    pub fn commit(self, client: &Client) -> Result<(), Error> {
        finish(client, self.held).map(drop)
    }
}

/// What [`Client::recover`] did about one note.
#[derive(Debug)]
pub struct Recovered {
    pub job: i32,
    /// `Ok(false)` when there was nothing left to do.
    pub result: Result<bool, Error>,
}

impl Client {
    /// Holds the job, to be canceled by [`Deletion::commit`].
    pub fn delete(&self, journal: &Journal, id: i32) -> Result<Deletion, Error> {
        let job = self.job(id)?;
        let path = journal.0.join(id.to_string());
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&journal.0)
            .map_err(Error::Journal)?;
        let file = lock(&path, true)
            .map_err(Error::Journal)?
            .ok_or(Error::NotPossible)?;
        let note = Note {
            server: self.server().to_string(),
            job: id,
            printer: job.printer.clone(),
            created: job.created.unwrap_or(0),
            release: false,
        };
        let mut held = Held { note, path, file };
        held.write().map_err(Error::Journal)?;
        let was_held = job.state == JobState::Held;
        if !was_held && let Err(e) = self.hold(id) {
            // Keep the note unless the job is known not to be held.
            if self.job(id).is_ok_and(|j| j.state != JobState::Held) {
                held.remove();
            }
            return Err(e);
        }
        Ok(Deletion {
            held,
            was_held,
            was_printing: job.state == JobState::Processing,
        })
    }

    /// Finishes the deletions of owners that are gone.
    pub fn recover(&self, journal: &Journal) -> Result<Vec<Recovered>, Error> {
        let server = self.server().to_string();
        let mut done = Vec::new();
        for path in journal.notes().map_err(Error::Journal)? {
            // Locked means its owner lives; gone means its owner just finished it.
            let Ok(Some(mut file)) = lock(&path, false) else {
                continue;
            };
            let mut text = String::new();
            file.read_to_string(&mut text).map_err(Error::Journal)?;
            let Some(note) = Note::decode(&text) else {
                // Cut off while being written, which is before the job was held.
                let _ = fs::remove_file(&path);
                continue;
            };
            if note.server == server {
                let job = note.job;
                done.push(Recovered {
                    job,
                    result: finish(self, Held { note, path, file }),
                });
            }
        }
        Ok(done)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_note_reads_back_and_a_cut_off_one_does_not() {
        let note = Note {
            server: "/tmp/x/cups.sock".into(),
            job: 12,
            printer: "attic".into(),
            created: 1_800_000_000,
            release: true,
        };
        let text = note.encode();
        assert_eq!(Note::decode(&text), Some(note));
        for end in 0..text.len() - 1 {
            assert_eq!(Note::decode(&text[..end]), None, "cut at {end}");
        }
    }

    #[test]
    fn a_locked_note_belongs_to_a_living_owner() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("1");
        let owner = lock(&path, true).unwrap();
        assert!(owner.is_some());
        assert!(lock(&path, false).unwrap().is_none());
        drop(owner);
        assert!(lock(&path, false).unwrap().is_some());
    }
}

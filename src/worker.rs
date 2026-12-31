//! The one thread that changes things on the print server, in the order they were asked for.
//! It owns the deletions that can still be undone, and the watcher.

use std::sync::Arc;
use std::sync::mpsc::{self, Sender};
use std::thread;
use std::time::Duration;

use pressman_core::{
    Bus, Client, Deletion, Error, Job, JobState, Journal, Timing, Update, Watcher, Which,
};

use crate::model::reorder;
use crate::{fl, testpage};

/// How many finished jobs are read to see where printing happened last. More than one,
/// for the ones whose printer is gone.
const LATELY: i32 = 20;

#[derive(Debug)]
pub enum Act {
    Hold(Vec<i32>),
    Release(Vec<i32>),
    /// `undoable` are held until [`Act::Commit`] or [`Act::Undo`]; `at_once` are on a printer
    /// that cannot hold, and are canceled.
    Delete {
        undoable: Vec<i32>,
        at_once: Vec<i32>,
    },
    /// Takes back the deletions of these jobs.
    Undo(Vec<i32>),
    Commit,
    /// The waiting jobs of a printer, in the order wanted.
    Order {
        printer: String,
        ids: Vec<i32>,
    },
    Pause(String),
    Resume(String),
    PrintAgain(i32),
    /// Sends jobs to another printer.
    MoveTo {
        ids: Vec<i32>,
        to: String,
    },
    ReadFinished,
    /// Reads the server again. Every request ends with that; this one asks for nothing else.
    Look,
    /// Prints our test page on this printer.
    TestPage(String),
    /// How many pages a job's file has.
    FilePages {
        id: i32,
        created: Option<i64>,
        pages: u32,
    },
    /// Cancels what is still to be canceled, answers, and ends.
    Quit(Sender<()>),
}

#[derive(Debug)]
pub enum Reply {
    /// Printers to look at when none is busy, best first: those of the newest finished
    /// jobs, then the default. Comes once, right before the first list.
    Usual(Vec<String>),
    Update(Update),
    Finished(Vec<Job>),
    /// These jobs could not be deleted.
    NotDeleted(Vec<i32>),
    /// Something asked for did not happen.
    Failed(Error, Asked),
}

/// What a failure was about, where that decides how it is said.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Asked {
    Move,
    Pause,
    Resume,
    Other,
}

/// Moves the jobs named until they are in the order given. Jobs not named keep their places.
fn arrange(client: &Client, printer: &str, order: &[i32]) -> Result<(), Error> {
    let mut now: Vec<i32> = client
        .jobs(Which::Queue)?
        .iter()
        .filter(|j| j.printer == printer)
        .filter(|j| matches!(j.state, JobState::Pending | JobState::Held))
        .map(|j| j.id)
        .collect();
    let mut wanted = now.clone();
    reorder(&mut wanted, order, |&id| id);
    for (place, &id) in wanted.iter().enumerate() {
        if now[place] != id {
            client.move_job(printer, id, place)?;
            now.retain(|&other| other != id);
            now.insert(place, id);
        }
    }
    Ok(())
}

fn test_page(client: &Client, printer: &str) -> Result<(), Error> {
    let printers = client.printers()?;
    let printer = printers
        .iter()
        .find(|p| p.name == printer)
        .ok_or(Error::NotFound)?;
    let (document, ticket) = testpage::job(client, printer)?;
    client
        .print_exact(&printer.name, &fl!("test-page"), &document, &ticket)
        .map(drop)
}

/// See [`Reply::Usual`]. A server that keeps no history leaves the default.
fn usual(client: &Client) -> Vec<String> {
    let lately = client.newest_finished(LATELY).unwrap_or_else(|e| {
        cosmic_ext_log::debug!(
            "history-unread",
            "Finished jobs were not read: {}",
            e.for_log()
        );
        Vec::new()
    });
    let default = client.default_printer().ok().flatten();
    lately
        .into_iter()
        .map(|j| j.printer)
        .chain(default)
        .collect()
}

/// Asks the worker. Dropping every handle ends it, leaving deletions for the next start.
#[derive(Clone)]
pub struct Worker(Sender<Act>);

impl Worker {
    /// `reply` is called on the worker's and the watcher's threads.
    pub fn start(
        client: Client,
        journal: Journal,
        bus: Bus,
        reply: impl Fn(Reply) + Send + Sync + 'static,
    ) -> Worker {
        let (send, receive) = mpsc::channel();
        let reply = Arc::new(reply);
        thread::spawn(move || {
            match client.recover(&journal) {
                Ok(done) => {
                    for recovered in done {
                        if let Err(e) = recovered.result {
                            cosmic_ext_log::error!(
                                "delete-failed",
                                "A deletion left over failed: {}",
                                e.for_log()
                            );
                        }
                    }
                }
                Err(e) => cosmic_ext_log::warning!(
                    "journal-unread",
                    "Deletions left over were not read: {}",
                    e.for_log()
                ),
            }
            let updates = reply.clone();
            let reader = client.clone();
            let mut first = true;
            let watcher = Watcher::start_noting(
                client.clone(),
                bus,
                Timing::default(),
                |line| cosmic_ext_log::debug!("page-count", "{line}"),
                move |update| {
                    // Read here, so that the first list already opens on the right printer.
                    if first && matches!(update, Update::Now(_)) {
                        first = false;
                        updates(Reply::Usual(usual(&reader)));
                    }
                    updates(Reply::Update(update));
                },
            );
            let mut pending: Vec<Deletion> = Vec::new();
            let refused = |asked, result: Result<(), Error>| {
                if let Err(e) = result {
                    cosmic_ext_log::error!(
                        "control-failed",
                        "A change to a job or printer failed: {}",
                        e.for_log()
                    );
                    reply(Reply::Failed(e, asked));
                }
            };
            let failed = |result| refused(Asked::Other, result);
            let mut history_lost = false;
            while let Ok(act) = receive.recv() {
                match act {
                    Act::Hold(ids) => ids.into_iter().for_each(|id| failed(client.hold(id))),
                    Act::Release(ids) => ids.into_iter().for_each(|id| failed(client.release(id))),
                    Act::Delete { undoable, at_once } => {
                        let (mut kept, mut errors) = (Vec::new(), Vec::new());
                        for id in undoable {
                            match client.delete(&journal, id) {
                                Ok(deletion) => pending.push(deletion),
                                Err(e) => {
                                    kept.push(id);
                                    errors.push(e);
                                }
                            }
                        }
                        for id in at_once {
                            if let Err(e) = client.cancel(id) {
                                kept.push(id);
                                errors.push(e);
                            }
                        }
                        // Before the errors: a refusal then offers no Undo for these.
                        if !kept.is_empty() {
                            reply(Reply::NotDeleted(kept));
                        }
                        errors.into_iter().for_each(|e| failed(Err(e)));
                    }
                    Act::Undo(ids) => {
                        let back;
                        (back, pending) = pending
                            .into_iter()
                            .partition(|d: &Deletion| ids.contains(&d.job_id()));
                        back.into_iter()
                            .for_each(|deletion| failed(deletion.undo(&client)));
                    }
                    Act::Commit => pending
                        .drain(..)
                        .for_each(|deletion| failed(deletion.commit(&client))),
                    Act::Order { printer, ids } => failed(arrange(&client, &printer, &ids)),
                    Act::Pause(printer) => refused(Asked::Pause, client.pause(&printer)),
                    Act::Resume(printer) => refused(Asked::Resume, client.resume(&printer)),
                    Act::PrintAgain(id) => failed(client.print_again(id)),
                    Act::MoveTo { ids, to } => ids
                        .into_iter()
                        .for_each(|id| refused(Asked::Move, client.move_to(id, &to))),
                    Act::ReadFinished => match client.jobs(Which::Finished) {
                        Ok(jobs) => {
                            if std::mem::take(&mut history_lost) {
                                cosmic_ext_log::info!(
                                    "history-back",
                                    "Finished jobs are read again"
                                );
                            }
                            reply(Reply::Finished(jobs));
                        }
                        // The watcher says that the server is gone.
                        Err(e) => {
                            if !std::mem::replace(&mut history_lost, true) {
                                cosmic_ext_log::warning!(
                                    "history-unread",
                                    "Finished jobs were not read: {}",
                                    e.for_log()
                                );
                            }
                        }
                    },
                    Act::Look => {}
                    Act::TestPage(printer) => failed(test_page(&client, &printer)),
                    Act::FilePages { id, created, pages } => {
                        watcher.file_pages(id, created, pages);
                        // Nothing on the server has changed.
                        continue;
                    }
                    Act::Quit(done) => {
                        pending
                            .drain(..)
                            .for_each(|deletion| failed(deletion.commit(&client)));
                        // The watcher ends its subscription when dropped.
                        drop(watcher);
                        let _ = done.send(());
                        return;
                    }
                }
                watcher.refresh();
            }
        });
        Worker(send)
    }

    pub fn ask(&self, act: Act) {
        // Fails only once the worker has ended.
        let _ = self.0.send(act);
    }

    /// Cancels the deletions still pending and waits for that, a few seconds at most. What
    /// does not get done is finished at the next start.
    pub fn quit(&self) {
        let (done, wait) = mpsc::channel();
        self.ask(Act::Quit(done));
        let _ = wait.recv_timeout(Duration::from_secs(5));
    }
}

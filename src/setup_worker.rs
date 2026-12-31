//! The printer setup's calls, off the UI thread and apart from the queue's worker, so that a slow add or search never
//! holds up a job. Changes to a printer run in the order asked for; what takes long runs on a thread of its own.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender};
use std::thread;
use std::time::{Duration, Instant};

use pressman_core::{
    AddError, Bus, Choice, Client, Error, Finding, Found, LookupError, Progress, Setup, Stored,
};

/// Why something was not done.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    NeedsDriver,
    NoAnswer,
    NotAllowed,
    /// The printer may still appear.
    NotYet,
    /// A document is printing there.
    Printing,
    Other,
}

impl Refusal {
    fn of(error: &Error) -> Refusal {
        match error {
            Error::NotAllowed => Refusal::NotAllowed,
            Error::Unreachable(_) => Refusal::NoAnswer,
            Error::Printing => Refusal::Printing,
            Error::StillAdding => Refusal::NotYet,
            _ => Refusal::Other,
        }
    }
}

/// What is known about the printers set up, beside what each says about itself.
#[derive(Clone, Debug, Default)]
pub struct Overview {
    pub findings: Vec<Finding>,
    pub default: Option<String>,
    /// Of the queues set up twice, those that come back by themselves once removed.
    pub automatic: BTreeSet<String>,
    /// What printers' announcements say, by queue: whether each scans and whether it faxes.
    pub announced: BTreeMap<String, (bool, bool)>,
}

#[derive(Clone, Debug)]
pub enum Reply {
    /// News of the search of this number.
    Search(u64, Progress),
    /// The answer about the address of this number.
    Looked(u64, Result<Found, LookupError>),
    /// The printer of the found entry `id` is the queue named, or why there is none.
    Added {
        id: String,
        name: String,
        result: Result<String, Refusal>,
    },
    Setup(Box<Setup>),
    Chosen(String, Choice, Result<Stored, Refusal>),
    Removed(String, Result<(), Refusal>),
    Overview(u64, Overview),
    Web(String, Option<String>),
}

enum Act {
    Read(String),
    Choose(String, Choice),
    Remove(String),
}

/// A search under way. Dropping it stops it.
#[derive(Debug)]
pub struct Search(Arc<AtomicBool>);

impl Drop for Search {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

type Send_ = Arc<dyn Fn(Reply) + Send + Sync>;

pub struct Setter {
    client: Client,
    bus: Bus,
    reply: Send_,
    ordered: Sender<Act>,
}

impl Setter {
    pub fn start(
        client: Client,
        bus: Bus,
        reply: impl Fn(Reply) + Send + Sync + 'static,
    ) -> Setter {
        let reply: Send_ = Arc::new(reply);
        let (ordered, acts) = mpsc::channel();
        let (own, say) = (client.clone(), reply.clone());
        thread::spawn(move || {
            let read = |queue: &str| match own.setup(queue) {
                Ok(setup) => say(Reply::Setup(Box::new(setup))),
                Err(e) => cosmic_ext_log::warning!(
                    "setup-unread",
                    "A printer's setup was not read: {}",
                    e.for_log()
                ),
            };
            while let Ok(act) = acts.recv() {
                match act {
                    Act::Read(queue) => read(&queue),
                    Act::Choose(queue, choice) => {
                        let result = own.choose(&queue, &choice).map_err(|e| {
                            cosmic_ext_log::error!(
                                "setup-change-failed",
                                "A printer's setup was not changed: {}",
                                e.for_log()
                            );
                            Refusal::of(&e)
                        });
                        read(&queue);
                        say(Reply::Chosen(queue, choice, result));
                    }
                    Act::Remove(queue) => {
                        let result = own.remove(&queue).map_err(|e| {
                            cosmic_ext_log::error!(
                                "printer-remove-failed",
                                "A printer was not removed: {}",
                                e.for_log()
                            );
                            Refusal::of(&e)
                        });
                        say(Reply::Removed(queue, result));
                    }
                }
            }
        });
        Setter {
            client,
            bus,
            reply,
            ordered,
        }
    }

    fn ordered(&self, act: Act) {
        // Fails only once the thread has ended.
        let _ = self.ordered.send(act);
    }

    pub fn read(&self, queue: &str) {
        self.ordered(Act::Read(queue.into()));
    }

    pub fn choose(&self, queue: &str, choice: Choice) {
        self.ordered(Act::Choose(queue.into(), choice));
    }

    pub fn remove(&self, queue: &str) {
        self.ordered(Act::Remove(queue.into()));
    }

    fn apart(&self, work: impl FnOnce(Client, Bus, Send_) + Send + 'static) {
        let (client, bus, reply) = (self.client.clone(), self.bus.clone(), self.reply.clone());
        thread::spawn(move || work(client, bus, reply));
    }

    pub fn overview(&self, number: u64) {
        self.apart(move |client, bus, reply| {
            let findings = client.findings(&bus).unwrap_or_else(|e| {
                cosmic_ext_log::warning!(
                    "overview-failed",
                    "The printers were not looked over: {}",
                    e.for_log()
                );
                Vec::new()
            });
            let default = client.default_printer().unwrap_or_default();
            let automatic = findings
                .iter()
                .filter_map(|f| match f {
                    Finding::Twice { queue, .. } => Some(queue),
                    Finding::Paper { .. } | Finding::Another { .. } => None,
                })
                .filter(|queue| client.setup(queue).is_ok_and(|s| s.automatic))
                .cloned()
                .collect();
            let announced = client.announced(&bus).unwrap_or_default();
            reply(Reply::Overview(
                number,
                Overview {
                    findings,
                    default,
                    automatic,
                    announced,
                },
            ));
        });
    }

    pub fn web(&self, queue: &str) {
        let queue = queue.to_owned();
        self.apart(move |client, bus, reply| {
            let url = client.web_page(&bus, &queue).unwrap_or_default();
            reply(Reply::Web(queue, url));
        });
    }

    pub fn add(&self, found: Found) {
        self.apart(move |client, bus, reply| {
            let result = client.add(&bus, &found).map_err(|e| {
                cosmic_ext_log::error!(
                    "printer-add-failed",
                    "A printer was not added: {}",
                    e.for_log()
                );
                match e {
                    AddError::NeedsDriver => Refusal::NeedsDriver,
                    AddError::NoAnswer => Refusal::NoAnswer,
                    AddError::NotAllowed => Refusal::NotAllowed,
                    AddError::NotYet => Refusal::NotYet,
                    AddError::Printing => Refusal::Printing,
                    AddError::BadAddress | AddError::Other(_) => Refusal::Other,
                }
            });
            reply(Reply::Added {
                id: found.id,
                name: found.name,
                result,
            });
        });
    }

    pub fn look(&self, number: u64, address: String) {
        self.apart(move |client, bus, reply| {
            reply(Reply::Looked(number, client.printer_at(&bus, &address)));
        });
    }

    pub fn search(&self, number: u64) -> Search {
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        self.apart(move |client, bus, reply| {
            let discovery = client.discover(bus);
            while !stopped.load(Ordering::Relaxed) {
                let asked = Instant::now();
                match discovery.next(Duration::from_millis(200)) {
                    Some(progress) => reply(Reply::Search(number, progress)),
                    // No wait: the search has gone without saying so.
                    None if asked.elapsed() < Duration::from_millis(100) => break,
                    None => {}
                }
            }
        });
        Search(stop)
    }
}

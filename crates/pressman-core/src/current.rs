//! What a printer says of itself while nothing is printing.
//!
//! CUPS learns a printer's state only while it sends a job, and repeats the last of it until
//! the next one: "out of paper" stays after the paper is in. While an idle printer is said to
//! have trouble, a thread asks the printer itself.

use std::collections::HashMap;
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use crate::address::Target;
use crate::client::Client;
use crate::count::find;
use crate::model::{JobState, PrinterState};
use crate::printer::{Failure, Question, Told, ask};
use crate::watch::{Bus, Snapshot};
use crate::words::by_printer;

/// How long one question to a printer may take.
const LIMIT: Duration = Duration::from_secs(4);
/// The longest pause between questions, in shortest pauses.
const SLOWEST: u32 = 10;

/// A printer's reasons and the papers it is loaded with.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Current {
    pub reasons: Vec<String>,
    pub loaded: Vec<String>,
}

fn reach(client: &Client, bus: &Bus, queue: &str) -> Option<Target> {
    let mut target = find(client, bus, queue, None).ok()?;
    match ask(&mut target, client.user(), Question::Kind, LIMIT) {
        Ok(Told::Kind {
            print_server: false,
        }) => Some(target),
        _ => None,
    }
}

/// The papers the printer of `queue` says are loaded, as IPP media names; none when it does
/// not say. It takes seconds where the printer is slow to answer.
pub fn loaded(client: &Client, bus: &Bus, queue: &str) -> Vec<String> {
    let Some(mut target) = reach(client, bus, queue) else {
        return Vec::new();
    };
    match ask(&mut target, client.user(), Question::Current, LIMIT) {
        Ok(Told::Current(current)) => current.loaded,
        _ => Vec::new(),
    }
}

struct Asked {
    /// CUPS's words the printer is asked about.
    about: Vec<String>,
    /// Dropping it ends the thread.
    _stop: Sender<()>,
    said: Arc<Mutex<Option<Vec<String>>>>,
}

/// The idle printers that CUPS says have trouble.
pub(crate) struct Fresh {
    client: Client,
    bus: Bus,
    shortest: Duration,
    changed: Arc<dyn Fn() + Send + Sync>,
    printers: HashMap<String, Asked>,
}

impl Fresh {
    pub fn new(
        client: Client,
        bus: Bus,
        shortest: Duration,
        changed: Arc<dyn Fn() + Send + Sync>,
    ) -> Fresh {
        Fresh {
            client,
            bus,
            shortest,
            changed,
            printers: HashMap::new(),
        }
    }

    pub fn clear(&mut self) {
        self.printers.clear();
    }

    /// Puts what the printers say in place of what CUPS remembers of them.
    pub fn apply(&mut self, snapshot: &mut Snapshot) {
        let mut before = std::mem::take(&mut self.printers);
        for printer in &mut snapshot.printers {
            let busy = snapshot
                .jobs
                .iter()
                .any(|j| j.printer == printer.name && j.state == JobState::Processing);
            if busy
                || printer.state != PrinterState::Idle
                || !printer.reasons.iter().any(|r| by_printer(r))
            {
                continue;
            }
            let asked = before
                .remove(&printer.name)
                .filter(|asked| asked.about == printer.reasons)
                .unwrap_or_else(|| self.start(&printer.name, &printer.reasons));
            let said = asked.said.lock().unwrap_or_else(|e| e.into_inner()).clone();
            self.printers.insert(printer.name.clone(), asked);
            if let Some(said) = said {
                printer.reasons.retain(|r| !by_printer(r));
                printer
                    .reasons
                    .extend(said.into_iter().filter(|r| by_printer(r)));
            }
        }
    }

    fn start(&self, queue: &str, about: &[String]) -> Asked {
        let (stop, stopped) = mpsc::channel::<()>();
        let said = Arc::new(Mutex::new(None));
        let told = said.clone();
        let (client, bus, shortest) = (self.client.clone(), self.bus.clone(), self.shortest);
        let (changed, queue) = (self.changed.clone(), queue.to_owned());
        thread::spawn(move || {
            let mut target = None;
            let mut pause = shortest;
            loop {
                target = target.or_else(|| reach(&client, &bus, &queue));
                let answer = target
                    .as_mut()
                    .map(|target| ask(target, client.user(), Question::Current, LIMIT));
                match answer {
                    Some(Ok(Told::Current(current))) => {
                        let mut said = told.lock().unwrap_or_else(|e| e.into_inner());
                        if said.as_ref() != Some(&current.reasons) {
                            *said = Some(current.reasons);
                            drop(said);
                            changed();
                            pause = shortest;
                        }
                    }
                    Some(Err(Failure::SignIn)) => return,
                    _ => {}
                }
                if !matches!(stopped.recv_timeout(pause), Err(RecvTimeoutError::Timeout)) {
                    return;
                }
                pause = (pause * 3 / 2).min(shortest * SLOWEST);
            }
        });
        Asked {
            about: about.to_vec(),
            _stop: stop,
            said,
        }
    }
}

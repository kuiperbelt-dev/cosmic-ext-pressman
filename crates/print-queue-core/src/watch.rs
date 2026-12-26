//! Telling a caller when printers or jobs change.
//!
//! CUPS announces changes on the system D-Bus to whoever holds a subscription with a `dbus:`
//! recipient. The watcher holds one, reads the server when a signal comes, and reads it on a
//! slow timer as well. Until a first signal shows that they arrive, it checks often while
//! something is printing, less often while nothing changes. For an own job on a printer, the printer is asked for its page
//! count (see `count.rs`).

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use ipp::model::DelimiterTag;
use ipp::value::IppValue;

use crate::client::{Client, Which};
use crate::count::{Counter, Note};
use crate::error::Error;
use crate::model::{Job, JobState, Printer, PrinterState};
use crate::quiet::{Key, Quiet};
use crate::wire::{self, Request, code};

/// The longest pause between checks while printing under a subscription, in `busy` pauses.
const UNCHANGED: u32 = 4;

/// Everything that is shown while it changes. Finished jobs are read when asked for.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Snapshot {
    pub printers: Vec<Printer>,
    /// As [`Which::Queue`] gives them.
    pub jobs: Vec<Job>,
}

impl Snapshot {
    /// Something is on a printer right now.
    pub fn printing(&self) -> bool {
        self.printers
            .iter()
            .any(|p| p.state == PrinterState::Printing)
            || self.jobs.iter().any(|j| j.state == JobState::Processing)
    }
}

#[derive(Debug)]
pub enum Update {
    /// The first reading, and each one that differs from the one before.
    Now(Snapshot),
    /// The server stopped answering. The next [`Update::Now`] ends this.
    Lost(Error),
}

/// Where to listen for CUPS's signals.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Bus {
    System,
    Address(String),
    /// Only the timer.
    Off,
}

#[derive(Debug, Clone, Copy)]
pub struct Timing {
    /// Between checks while printing, when no signals are known to arrive.
    pub busy: Duration,
    /// Between checks otherwise.
    pub idle: Duration,
    /// How long a subscription lasts without renewal, so one left by a crash goes away.
    pub lease: Duration,
    /// After a signal, the wait for more before reading.
    pub settle: Duration,
    /// The shortest pause between two questions to a printer.
    pub printer: Duration,
}

impl Default for Timing {
    fn default() -> Timing {
        Timing {
            busy: Duration::from_secs(2),
            idle: Duration::from_secs(30),
            lease: Duration::from_secs(30 * 60),
            settle: Duration::from_millis(250),
            printer: Duration::from_secs(2),
        }
    }
}

impl Timing {
    /// `unchanged` is how many readings in a row were as the one before, counted only under
    /// a subscription: a server that has nothing new also signals nothing.
    fn pause(&self, printing: bool, signals_arrive: bool, unchanged: u32) -> Duration {
        if printing && !signals_arrive {
            (self.busy * (1 << unchanged.min(8)).min(UNCHANGED)).min(self.idle)
        } else {
            self.idle
        }
    }
}

enum Wake {
    Signal,
    Refresh,
    /// A printer's page count changed.
    Counted,
    /// How many pages a job's file has.
    FilePages(Key, u32),
    Stop,
}

/// Watches until dropped.
pub struct Watcher {
    wake: Sender<Wake>,
    thread: Option<JoinHandle<()>>,
}

impl Watcher {
    /// `on_update` is called on the watcher's own thread.
    pub fn start(
        client: Client,
        bus: Bus,
        timing: Timing,
        on_update: impl FnMut(Update) + Send + 'static,
    ) -> Watcher {
        Watcher::start_noting(client, bus, timing, |_| {}, on_update)
    }

    /// [`Watcher::start`], with `note` called with lines for a log about where page counts
    /// come from. They hold job numbers, never names or addresses.
    pub fn start_noting(
        client: Client,
        bus: Bus,
        timing: Timing,
        note: impl Fn(String) + Send + Sync + 'static,
        on_update: impl FnMut(Update) + Send + 'static,
    ) -> Watcher {
        let (wake, woken) = mpsc::channel();
        let signals = wake.clone();
        let counted = wake.clone();
        let note: Note = Arc::new(note);
        let thread = thread::spawn(move || {
            let listener = Listener::start(&bus, signals);
            let changed = Arc::new(move || {
                let _ = counted.send(Wake::Counted);
            });
            let counter = Counter::new(client.clone(), bus, timing.printer, changed, note);
            run(
                &client,
                listener.is_some(),
                timing,
                &woken,
                counter,
                on_update,
            );
            if let Some(listener) = listener {
                listener.stop();
            }
        });
        Watcher {
            wake,
            thread: Some(thread),
        }
    }

    /// Reads now, as after a control was used.
    pub fn refresh(&self) {
        // Fails only when the thread is gone, and then there is nothing to wake.
        let _ = self.wake.send(Wake::Refresh);
    }

    /// Says how many pages the file of a job has, which tells when its last page is out.
    pub fn file_pages(&self, id: i32, created: Option<i64>, pages: u32) {
        let _ = self.wake.send(Wake::FilePages((id, created), pages));
    }
}

impl Drop for Watcher {
    fn drop(&mut self) {
        let _ = self.wake.send(Wake::Stop);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn run(
    client: &Client,
    listening: bool,
    timing: Timing,
    woken: &Receiver<Wake>,
    mut counter: Counter,
    mut on_update: impl FnMut(Update),
) {
    let mut subscription = None;
    let mut renew_at = Instant::now();
    let mut signals_arrive = false;
    let mut unchanged = 0;
    // The server's last answer, and what was last reported: that with the printers' counts.
    let mut read: Option<Snapshot> = None;
    let mut last: Option<Snapshot> = None;
    let mut lost = false;
    let mut read_at = Instant::now();
    let mut quiet = Quiet::default();
    let mut file_pages: HashMap<Key, u32> = HashMap::new();
    // When a reason held back is due.
    let mut due: Option<Instant>;
    loop {
        if Instant::now() >= read_at {
            // Subscribing comes before reading, so that no change falls between the two.
            if listening && Instant::now() >= renew_at {
                let kept = subscription.filter(|&id| client.renew(id, timing.lease).is_ok());
                subscription = kept.or_else(|| client.subscribe(timing.lease).ok());
                let third = timing.lease / 3;
                let wait = if subscription.is_some() {
                    third
                } else {
                    third.min(timing.idle)
                };
                renew_at = Instant::now() + wait;
            }
            match client.snapshot() {
                Ok(now) => {
                    if lost {
                        // A server that comes back may have forgotten the subscription.
                        lost = false;
                        renew_at = Instant::now();
                    }
                    let same = subscription.is_some() && read.as_ref() == Some(&now);
                    unchanged = if same { unchanged + 1 } else { 0 };
                    read = Some(now);
                }
                Err(e) => {
                    if !lost {
                        on_update(Update::Lost(e));
                    }
                    lost = true;
                    read = None;
                    last = None;
                    counter.clear();
                }
            }
            let printing = read.as_ref().is_some_and(Snapshot::printing);
            let mut pause = timing.pause(printing, signals_arrive, unchanged);
            if subscription.is_some() {
                pause = pause.min(renew_at.saturating_duration_since(Instant::now()));
            }
            read_at = Instant::now() + pause;
        }
        due = None;
        if let Some(mut now) = read.clone() {
            counter.apply(&mut now);
            due = quiet.apply(&mut now, &file_pages, Instant::now());
            if last.as_ref() != Some(&now) {
                on_update(Update::Now(now.clone()));
                last = Some(now);
            }
        }
        let until = due.map_or(read_at, |due| due.min(read_at));
        match woken.recv_timeout(until.saturating_duration_since(Instant::now())) {
            Ok(Wake::Signal) => {
                signals_arrive = true;
                // Changes come in bursts; one reading covers them all.
                thread::sleep(timing.settle);
                if !settled(woken, &mut file_pages) {
                    break;
                }
                read_at = Instant::now();
            }
            Ok(Wake::Refresh) => read_at = Instant::now(),
            Ok(Wake::FilePages(job, pages)) => {
                file_pages.insert(job, pages);
            }
            Ok(Wake::Counted) | Err(RecvTimeoutError::Timeout) => {}
            Ok(Wake::Stop) | Err(RecvTimeoutError::Disconnected) => break,
        }
    }
    if let Some(id) = subscription {
        // The lease ends it anyway if this does not get through.
        let _ = client.unsubscribe(id);
    }
}

/// Takes in what arrived while a signal's burst settled. The reading that follows covers the
/// rest of it, but a file's number of pages is said only once. False when told to stop.
fn settled(woken: &Receiver<Wake>, file_pages: &mut HashMap<Key, u32>) -> bool {
    for wake in woken.try_iter() {
        match wake {
            Wake::FilePages(job, pages) => {
                file_pages.insert(job, pages);
            }
            Wake::Stop => return false,
            Wake::Signal | Wake::Refresh | Wake::Counted => {}
        }
    }
    true
}

struct Listener {
    connection: zbus::Connection,
    thread: JoinHandle<()>,
}

impl Listener {
    fn start(bus: &Bus, wake: Sender<Wake>) -> Option<Listener> {
        let builder = match bus {
            Bus::System => zbus::connection::Builder::system(),
            Bus::Address(address) => zbus::connection::Builder::address(address.as_str()),
            Bus::Off => return None,
        };
        let (connection, mut signals) = zruntime::block_on(async {
            let connection = builder.build().await?;
            let rule = zbus::MatchRule::builder()
                .msg_type(zbus::message::Type::Signal)
                .interface("org.cups.cupsd.Notifier")
                .build()?;
            let signals = zbus::MessageStream::for_match_rule(rule, &connection, None).await?;
            zbus::Result::Ok((connection, signals))
        })
        .ok()?;
        // What the signals say (job titles among it) is not read: the server is asked instead.
        let thread = thread::spawn(move || {
            while let Some(Ok(_)) = zruntime::block_on(signals.next()) {
                if wake.send(Wake::Signal).is_err() {
                    break;
                }
            }
        });
        Some(Listener { connection, thread })
    }

    fn stop(self) {
        let _ = zruntime::block_on(self.connection.close());
        let _ = self.thread.join();
    }
}

impl Client {
    pub fn snapshot(&self) -> Result<Snapshot, Error> {
        Ok(Snapshot {
            printers: self.printers()?,
            jobs: self.jobs(Which::Queue)?,
        })
    }

    fn subscription_request(&self, operation: u16) -> Result<Request, Error> {
        let mut request = Request::new(operation)?;
        request.attribute("printer-uri", wire::uri("ipp://localhost/")?)?;
        request.user(self.user())?;
        Ok(request)
    }

    /// Asks the server to announce changes on D-Bus. Returns the subscription's number.
    fn subscribe(&self, lease: Duration) -> Result<i32, Error> {
        let mut request = self.subscription_request(code::CREATE_PRINTER_SUBSCRIPTIONS)?;
        let group = DelimiterTag::SubscriptionAttributes;
        request.add(group, "notify-recipient-uri", wire::uri("dbus://")?)?;
        let events = [
            "printer-added",
            "printer-deleted",
            "printer-modified",
            "printer-state-changed",
            "printer-stopped",
            "job-created",
            "job-completed",
            "job-state-changed",
            "job-config-changed",
            "job-progress",
        ];
        let events = events
            .iter()
            .map(|e| wire::keyword(e))
            .collect::<Result<Vec<_>, _>>()?;
        request.add(group, "notify-events", IppValue::Array(events))?;
        request.add(group, "notify-lease-duration", seconds(lease))?;
        let answer = self.send(request, "/")?;
        answer
            .groups(group)
            .find_map(|g| match g.get("notify-subscription-id")?.value() {
                IppValue::Integer(id) => Some(*id),
                _ => None,
            })
            .ok_or(Error::Protocol("no subscription number"))
    }

    fn renew(&self, subscription: i32, lease: Duration) -> Result<(), Error> {
        let mut request = self.subscription_request(code::RENEW_SUBSCRIPTION)?;
        request.attribute("notify-subscription-id", IppValue::Integer(subscription))?;
        request.add(
            DelimiterTag::SubscriptionAttributes,
            "notify-lease-duration",
            seconds(lease),
        )?;
        self.send(request, "/").map(drop)
    }

    fn unsubscribe(&self, subscription: i32) -> Result<(), Error> {
        let mut request = self.subscription_request(code::CANCEL_SUBSCRIPTION)?;
        request.attribute("notify-subscription-id", IppValue::Integer(subscription))?;
        self.send(request, "/").map(drop)
    }
}

fn seconds(lease: Duration) -> IppValue {
    IppValue::Integer(i32::try_from(lease.as_secs()).unwrap_or(i32::MAX).max(1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checks_are_frequent_only_while_printing_without_signals() {
        let t = Timing::default();
        let secs = |printing, signals| t.pause(printing, signals, 0).as_secs();
        assert_eq!(secs(true, false), 2);
        assert_eq!(secs(true, true), 30);
        assert_eq!(secs(false, false), 30);
        assert_eq!(secs(false, true), 30);
    }

    #[test]
    fn checks_slow_down_while_nothing_changes() {
        let t = Timing::default();
        let secs = |unchanged| t.pause(true, false, unchanged).as_secs();
        assert_eq!([0, 1, 2, 3, 100].map(secs), [2, 4, 8, 8, 8]);
        assert_eq!(t.pause(true, true, 3).as_secs(), 30);
        assert_eq!(t.pause(false, false, 3).as_secs(), 30);
    }

    #[test]
    fn the_pages_of_a_file_are_not_lost_in_a_burst_of_signals() {
        let (wake, woken) = mpsc::channel();
        for w in [
            Wake::Signal,
            Wake::FilePages((7, None), 3),
            Wake::Refresh,
            Wake::FilePages((8, Some(2)), 1),
        ] {
            wake.send(w).unwrap();
        }
        let mut pages = HashMap::new();
        assert!(settled(&woken, &mut pages));
        assert_eq!(pages, HashMap::from([((7, None), 3), ((8, Some(2)), 1)]));

        // A stop is heard, wherever it stands.
        for w in [Wake::Signal, Wake::Stop, Wake::Counted] {
            wake.send(w).unwrap();
        }
        assert!(!settled(&woken, &mut pages));
    }

    #[test]
    fn printing_is_a_busy_printer_or_a_job_on_it() {
        assert!(!Snapshot::default().printing());
        let busy = Printer {
            state: PrinterState::Printing,
            ..Default::default()
        };
        assert!(
            Snapshot {
                printers: vec![busy],
                jobs: vec![]
            }
            .printing()
        );
        let job = |state| Snapshot {
            printers: vec![],
            jobs: vec![Job {
                state,
                ..Default::default()
            }],
        };
        assert!(job(JobState::Processing).printing());
        assert!(!job(JobState::Pending).printing());
    }
}

//! Telling a caller when printers or jobs change.
//!
//! CUPS announces changes on the system D-Bus to whoever holds a subscription with a `dbus:`
//! recipient. The watcher holds one, reads the server when a signal comes, and reads it on a
//! slow timer as well. Until a first signal shows that they arrive, it checks often while
//! something is printing, less often while nothing changes. For an own job on a printer, the printer is asked for its page
//! count (see `count.rs`), and an idle one that is said to have trouble whether it still has it
//! (see `current.rs`).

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
use crate::current::Fresh;
use crate::discover::queue_identity;
use crate::error::Error;
use crate::identity::Identity;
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
            let devices = Devices::new(bus.clone());
            let fresh = Fresh::new(client.clone(), bus.clone(), timing.printer, changed.clone());
            let counter = Counter::new(client.clone(), bus, timing.printer, changed, note);
            run(
                &client,
                listener.is_some(),
                timing,
                &woken,
                (counter, fresh),
                devices,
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
    (mut counter, mut fresh): (Counter, Fresh),
    mut devices: Devices,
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
                Ok(mut now) => {
                    devices.hide_doubled(&mut now);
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
                    fresh.clear();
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
            fresh.apply(&mut now);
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

/// What each queue's address says about its device. An address is looked up once.
struct Devices {
    bus: Bus,
    known: HashMap<String, Identity>,
}

impl Devices {
    fn new(bus: Bus) -> Devices {
        Devices {
            bus,
            known: HashMap::new(),
        }
    }

    fn of(&mut self, printer: &Printer) -> Identity {
        let address = printer.address.clone().unwrap_or_default();
        let bus = &self.bus;
        self.known
            .entry(address)
            .or_insert_with_key(|address| queue_identity(address, bus))
            .clone()
    }

    /// Leaves out a queue CUPS made on demand while a saved one is the same device, unless a
    /// document waits there.
    fn hide_doubled(&mut self, now: &mut Snapshot) {
        if !now.printers.iter().any(|p| p.temporary) {
            return;
        }
        let saved: Vec<Printer> = now
            .printers
            .iter()
            .filter(|p| !p.temporary)
            .cloned()
            .collect();
        let told = |p: &Printer| queue_identity(p.address.as_deref().unwrap_or(""), &Bus::Off);
        now.printers.retain(|p| {
            !p.temporary || now.jobs.iter().any(|j| j.printer == p.name) || {
                // What the addresses say by themselves comes first: a lookup of a printer
                // that is off takes seconds.
                let this = told(p);
                !saved.iter().any(|s| told(s).same(&this)) && {
                    let this = self.of(p);
                    !saved.iter().any(|s| self.of(s).same(&this))
                }
            }
        });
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

//! Changes are reported, by CUPS's signals where there is a bus and by the timer otherwise.

mod rig;

use std::os::unix::net::UnixListener;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use print_queue_core::{Bus, Error, JobState, Snapshot, Timing, Update, Watcher};
use rig::{PRINTER, Rig, wait};

/// A timer too slow to be what reports a change within a test.
const NEVER: Duration = Duration::from_secs(600);
/// How soon a change has to show.
const SOON: Duration = Duration::from_secs(5);

fn timing(busy: Duration, idle: Duration) -> Timing {
    Timing {
        busy,
        idle,
        settle: Duration::from_millis(20),
        ..Timing::default()
    }
}

fn watch(rig: &Rig, bus: Bus, timing: Timing) -> (Watcher, Receiver<Update>) {
    let (tx, rx) = channel();
    let watcher = Watcher::start(rig.client(), bus, timing, move |u| {
        let _ = tx.send(u);
    });
    (watcher, rx)
}

/// Waits for a reading that satisfies `wanted`.
fn until(updates: &Receiver<Update>, what: &str, wanted: impl Fn(&Snapshot) -> bool) -> Snapshot {
    let deadline = Instant::now() + SOON;
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        match updates.recv_timeout(left) {
            Ok(Update::Now(snapshot)) if wanted(&snapshot) => return snapshot,
            Ok(Update::Now(_)) => {}
            Ok(Update::Lost(e)) => panic!("lost the server: {e}"),
            Err(_) => panic!("no sign of {what}"),
        }
    }
}

fn state_of(snapshot: &Snapshot, id: i32) -> Option<JobState> {
    snapshot.jobs.iter().find(|j| j.id == id).map(|j| j.state)
}

#[test]
fn signals_report_changes_while_the_timer_sleeps() {
    let rig = Rig::start(&["--bus"]);
    let (watcher, updates) = watch(&rig, Bus::Address(rig.bus()), timing(NEVER, NEVER));
    let first = until(&updates, "the first reading", |_| true);
    assert_eq!(first.printers[0].name, PRINTER);
    assert!(first.jobs.is_empty());

    let id = rig.send("Map.pdf");
    until(&updates, "the job", |s| {
        state_of(s, id) == Some(JobState::Processing)
    });
    rig.client().hold(id).unwrap();
    until(&updates, "the hold", |s| {
        state_of(s, id) == Some(JobState::Held)
    });
    rig.client().cancel(id).unwrap();
    until(&updates, "the job leaving", |s| state_of(s, id).is_none());
    drop(watcher);
}

#[test]
fn the_subscription_is_renewed_and_in_the_end_canceled() {
    let rig = Rig::start(&["--bus"]);
    let short = Timing {
        lease: Duration::from_secs(3),
        ..timing(NEVER, NEVER)
    };
    let (watcher, updates) = watch(&rig, Bus::Address(rig.bus()), short);
    until(&updates, "the first reading", |_| true);
    wait("two renewals", || rig.answered("Renew-Subscription") >= 2);
    // Well past the first lease, signals still arrive.
    std::thread::sleep(Duration::from_secs(2));
    let id = rig.send("Map.pdf");
    until(&updates, "the job", |s| state_of(s, id).is_some());
    assert_eq!(rig.answered("Create-Printer-Subscriptions"), 1);
    drop(watcher);
    // The server writes its log after it answers.
    wait("the cancel in the log", || {
        rig.answered("Cancel-Subscription") == 1
    });
}

#[test]
fn without_a_bus_the_timer_reports_changes_once_each() {
    let rig = Rig::start(&[]);
    let quick = Duration::from_millis(50);
    let (watcher, updates) = watch(&rig, Bus::Off, timing(quick, quick));
    until(&updates, "the first reading", |_| true);
    let id = rig.send("Map.pdf");
    // The last thing to happen: the device has the whole job, and CUPS waits for it to finish.
    until(&updates, "the job on the printer", |s| {
        state_of(s, id) == Some(JobState::Processing)
            && s.printers[0]
                .reasons
                .iter()
                .any(|r| r == "cups-waiting-for-job-completed")
    });
    // Ten checks, however long they take: nothing new, nothing said.
    let before = rig.answered("Get-Jobs");
    wait("ten more checks", || {
        rig.answered("Get-Jobs") >= before + 10
    });
    assert!(updates.try_recv().is_err());
    assert_eq!(rig.answered("Create-Printer-Subscriptions"), 0);
    drop(watcher);
}

#[test]
fn while_printing_the_shorter_pause_applies() {
    let rig = Rig::start(&[]);
    let id = rig.send("Map.pdf");
    rig.wait_for_state(id, JobState::Processing);
    let (_watcher, updates) = watch(&rig, Bus::Off, timing(Duration::from_millis(50), NEVER));
    until(&updates, "the job", |s| {
        state_of(s, id) == Some(JobState::Processing)
    });
    rig.client().hold(id).unwrap();
    until(&updates, "the hold", |s| {
        state_of(s, id) == Some(JobState::Held)
    });
}

#[test]
fn refresh_reads_at_once() {
    let rig = Rig::start(&[]);
    let (watcher, updates) = watch(&rig, Bus::Off, timing(NEVER, NEVER));
    until(&updates, "the first reading", |_| true);
    let id = rig.send("Map.pdf");
    watcher.refresh();
    until(&updates, "the job", |s| state_of(s, id).is_some());
}

#[test]
fn a_server_that_goes_away_is_reported_once_and_found_again() {
    let rig = Rig::start(&["--bus"]);
    let id = rig.send("Map.pdf");
    // A held job stays as it is across the server's restart.
    rig.client().hold(id).unwrap();
    let quick = Duration::from_millis(100);
    let (_watcher, updates) = watch(&rig, Bus::Address(rig.bus()), timing(quick, quick));
    until(&updates, "the job", |s| state_of(s, id).is_some());

    rig.server_running(false);
    let deadline = Instant::now() + SOON;
    loop {
        match updates.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            Ok(Update::Lost(e)) => break assert!(matches!(e, Error::Unreachable(_)), "{e}"),
            Ok(Update::Now(_)) => {}
            Err(_) => panic!("the loss was not reported"),
        }
    }
    // Something that hangs up on every caller, to count how often the watcher tries.
    let socket = rig.path("cups.sock");
    let listener = UnixListener::bind(&socket).unwrap();
    listener.set_nonblocking(true).unwrap();
    let until_then = Instant::now() + Duration::from_secs(1);
    let mut calls = 0;
    while Instant::now() < until_then {
        match listener.accept() {
            Ok(_) => calls += 1,
            Err(_) => std::thread::sleep(Duration::from_millis(1)),
        }
    }
    // One per pause of 100 ms, never a loop without pauses.
    assert!((3..=14).contains(&calls), "{calls} calls in a second");
    drop(listener);
    std::fs::remove_file(&socket).unwrap();
    assert!(updates.try_recv().is_err(), "the loss is reported once");
    rig.server_running(true);
    until(&updates, "the job again", |s| state_of(s, id).is_some());
}

#[test]
fn once_signals_arrive_printing_needs_no_frequent_checks() {
    let rig = Rig::start(&["--bus"]);
    let quick = Duration::from_millis(50);
    let (_watcher, updates) = watch(&rig, Bus::Address(rig.bus()), timing(quick, NEVER));
    until(&updates, "the first reading", |_| true);
    let id = rig.send("Map.pdf");
    until(&updates, "the job on the printer", |s| {
        state_of(s, id) == Some(JobState::Processing)
    });
    // Let the last signals of the start pass, then count the readings.
    std::thread::sleep(Duration::from_millis(500));
    let before = rig.answered("Get-Jobs");
    std::thread::sleep(Duration::from_millis(600));
    assert!(
        rig.answered("Get-Jobs") - before <= 1,
        "still checking often"
    );
}

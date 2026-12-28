//! The worker against a private CUPS server: what the window asks for happens there.

#[path = "../crates/print-queue-core/tests/rig/mod.rs"]
mod rig;

use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

use cosmic_ext_print_queue::worker::{Act, Reply, Worker};
use print_queue_core::{Bus, Error, JobState};
use rig::{PRINTER, Rig, wait};

fn start(rig: &Rig, user: Option<&str>) -> (Worker, Receiver<Reply>) {
    let client = user.map_or_else(|| rig.client(), |u| rig.client_as(u));
    let (send, receive) = mpsc::channel();
    let worker = Worker::start(client, rig.journal(), Bus::Off, move |reply| {
        let _ = send.send(reply);
    });
    (worker, receive)
}

/// The first reply that `pick` takes, skipping the watcher's.
fn expect<T>(replies: &Receiver<Reply>, pick: impl Fn(Reply) -> Option<T>) -> T {
    loop {
        let reply = replies
            .recv_timeout(Duration::from_secs(20))
            .expect("a reply");
        if let Some(found) = pick(reply) {
            return found;
        }
    }
}

#[test]
fn the_order_asked_for_is_the_order_cups_prints_in() {
    let rig = Rig::start(&[]);
    let printing = rig.send("printing");
    rig.wait_for_state(printing, JobState::Processing);
    let ids: Vec<i32> = ["a", "b", "c", "d"].map(|n| rig.send(n)).to_vec();
    let [a, b, c, d] = ids[..] else {
        unreachable!()
    };
    let (worker, _replies) = start(&rig, None);
    let order = |wanted: Vec<i32>| {
        worker.ask(Act::Order {
            printer: PRINTER.into(),
            ids: wanted.clone(),
        });
        wait("the order", || rig.waiting_by_cups(printing) == wanted);
    };
    order(vec![d, a, b, c]);
    order(vec![a, b, c, d]);
    order(vec![c, d, a, b]);
    // Jobs that are not named stay in their places.
    worker.ask(Act::Order {
        printer: PRINTER.into(),
        ids: vec![b, c],
    });
    wait("the order", || {
        rig.waiting_by_cups(printing) == [b, d, a, c]
    });
}

#[test]
fn hold_release_delete_undo_and_quit() {
    let rig = Rig::start(&[]);
    let printing = rig.send("printing");
    let (a, b) = (rig.send("a"), rig.send("b"));
    let (worker, _replies) = start(&rig, None);
    worker.ask(Act::Hold(vec![a, b]));
    rig.wait_for_state(a, JobState::Held);
    rig.wait_for_state(b, JobState::Held);
    worker.ask(Act::Release(vec![a]));
    rig.wait_for_state(a, JobState::Pending);
    let delete = |ids: Vec<i32>| {
        worker.ask(Act::Delete {
            undoable: ids,
            at_once: vec![],
        })
    };
    delete(vec![a, b]);
    rig.wait_for_state(a, JobState::Held);
    // Only the job named comes back; the other is still to be taken back, or canceled.
    worker.ask(Act::Undo(vec![a]));
    rig.wait_for_state(a, JobState::Pending);
    assert_eq!((rig.state(b), rig.notes()), (JobState::Held, 1));
    worker.ask(Act::Undo(vec![b]));
    wait("the second note is gone", || rig.notes() == 0);
    assert_eq!(rig.state(b), JobState::Held);
    delete(vec![a]);
    worker.ask(Act::Commit);
    rig.wait_for_state(a, JobState::Canceled);
    delete(vec![b]);
    worker.quit();
    assert_eq!(rig.state(b), JobState::Canceled);
    assert_eq!(rig.notes(), 0);
    assert_eq!(rig.state(printing), JobState::Processing);
}

#[test]
fn a_job_of_someone_else_is_reported_as_not_deleted() {
    let rig = Rig::start(&["--not-admin"]);
    rig.send("printing");
    let theirs = rig.send_as(Some("someone"), "theirs");
    let mine = rig.send("mine");
    let (worker, replies) = start(&rig, None);
    worker.ask(Act::Delete {
        undoable: vec![theirs, mine],
        at_once: vec![],
    });
    // What was kept is said first, so that the refusal does not offer to undo it.
    let kept = expect(&replies, |r| match r {
        Reply::NotDeleted(ids) => Some(ids),
        Reply::Failed(e, _) => panic!("refused before saying what was kept: {e}"),
        _ => None,
    });
    assert_eq!(kept, [theirs]);
    let e = expect(&replies, |r| match r {
        Reply::Failed(e, _) => Some(e),
        _ => None,
    });
    assert!(matches!(e, Error::NotAllowed), "{e}");
    worker.quit();
    rig.wait_for_state(mine, JobState::Canceled);
    assert_eq!(rig.state(theirs), JobState::Pending);
}

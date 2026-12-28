//! The pages of a printing job are the printer's count, not CUPS's, which runs ahead.

mod rig;

use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use print_queue_core::{Bus, Job, JobState, Snapshot, Timing, Update, Watcher};
use rig::{Rig, wait};

const PRINTER: &str = "laser";

struct Watched {
    _watcher: Watcher,
    updates: Receiver<Update>,
    notes: Arc<Mutex<Vec<String>>>,
    /// The counts reported for the job, in order, without repeats.
    counts: Vec<u32>,
}

impl Watched {
    fn start(rig: &Rig) -> Watched {
        let timing = Timing {
            busy: Duration::from_millis(100),
            printer: Duration::from_millis(100),
            settle: Duration::from_millis(20),
            ..Timing::default()
        };
        let (tx, updates) = channel();
        let notes = Arc::new(Mutex::new(Vec::new()));
        let noted = notes.clone();
        let watcher = Watcher::start_noting(
            rig.client(),
            Bus::Off,
            timing,
            move |line| noted.lock().unwrap().push(line),
            move |u| {
                let _ = tx.send(u);
            },
        );
        Watched {
            _watcher: watcher,
            updates,
            notes,
            counts: Vec::new(),
        }
    }

    /// Takes in updates until `done`.
    fn until(&mut self, id: i32, what: &str, done: impl Fn(&Snapshot, Option<&Job>) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(40);
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let Ok(Update::Now(snapshot)) = self.updates.recv_timeout(left) else {
                panic!("no sign of {what}: {:?}", self.notes.lock().unwrap());
            };
            let job = snapshot.jobs.iter().find(|j| j.id == id);
            if let Some(job) = job
                && self.counts.last() != Some(&job.pages_done)
            {
                self.counts.push(job.pages_done);
            }
            if done(&snapshot, job) {
                return;
            }
        }
    }

    fn noted(&self, text: &str) -> bool {
        self.notes.lock().unwrap().iter().any(|l| l.contains(text))
    }
}

fn requests(rig: &Rig, from: &str) -> Vec<u16> {
    let log = std::fs::read_to_string(rig.path(PRINTER).join("requests.log")).unwrap_or_default();
    log.lines()
        .filter_map(|l| {
            let mut words = l.split(' ').skip(1);
            (words.next() == Some(from)).then(|| words.next()?.parse().ok())?
        })
        .collect()
}

fn paper(rig: &Rig, pages: u32) {
    std::fs::write(rig.path(PRINTER).join("paper"), pages.to_string()).unwrap();
}

/// A rig with one made-up IPP printer and a job of four pages on it, nothing on paper yet.
fn printing(options: &[&str]) -> (Rig, i32) {
    let rig = Rig::start(&["--no-printers"]);
    rig.ipp_printer(PRINTER, options);
    paper(&rig, 0);
    let id = rig.send_pages(PRINTER, "Map.pdf", 4);
    (rig, id)
}

fn processing(job: Option<&Job>) -> bool {
    job.is_some_and(|j| j.state == JobState::Processing)
}

#[test]
fn the_count_is_the_printers_while_cups_is_ahead() {
    let (rig, id) = printing(&[]);
    wait("CUPS to have counted every page", || {
        rig.job(id).pages_done == 4
    });
    let mut watched = Watched::start(&rig);
    watched.until(id, "the job", |_, j| processing(j));
    wait("the printer to be asked about the job", || {
        requests(&rig, "other").contains(&9)
    });
    for pages in 1..=3 {
        paper(&rig, pages);
        watched.until(id, "the next page", |_, j| {
            j.is_some_and(|j| j.pages_done == pages)
        });
        assert_eq!(rig.job(id).pages_done, 4, "CUPS's own number");
    }
    paper(&rig, 4);
    watched.until(id, "the end of the job", |_, j| j.is_none());
    let mut counts = watched.counts.clone();
    counts.dedup();
    assert!(counts.starts_with(&[0, 1, 2, 3]), "{counts:?}");
    assert!(counts.is_sorted(), "{counts:?}");
    assert!(watched.noted("pages counted by the printer"));

    // Get-Printer-Attributes, Get-Jobs and Get-Job-Attributes are all that was sent.
    let ours = requests(&rig, "other");
    assert!(ours.iter().all(|op| [9, 10, 11].contains(op)), "{ours:?}");
    // With the job gone, nothing more is asked.
    let before = ours.len();
    std::thread::sleep(Duration::from_millis(700));
    assert_eq!(requests(&rig, "other").len(), before);
}

#[test]
fn a_printer_without_a_count_gives_no_number() {
    let (rig, id) = printing(&["--count", "none"]);
    wait("CUPS to have counted every page", || {
        rig.job(id).pages_done == 4
    });
    let mut watched = Watched::start(&rig);
    watched.until(id, "the job", |_, j| processing(j));
    wait("the printer to be left alone", || {
        watched.noted("the printer gives no page count")
    });
    let before = requests(&rig, "other").len();
    std::thread::sleep(Duration::from_millis(700));
    assert_eq!(requests(&rig, "other").len(), before);
    // Everything CUPS reported has come by now, and no number with it.
    rig.client().hold(id).unwrap();
    watched.until(id, "the hold", |_, j| {
        j.is_some_and(|j| j.state == JobState::Held)
    });
    let counted = &watched.counts[..watched.counts.len() - 1];
    assert!(counted.iter().all(|&n| n == 0), "{:?}", watched.counts);
}

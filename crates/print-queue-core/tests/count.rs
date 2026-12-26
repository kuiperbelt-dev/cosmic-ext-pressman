//! The pages of a printing job are the printer's count, not CUPS's, which runs ahead.

mod rig;

use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use print_queue_core::{Bus, Job, JobState, Snapshot, Timing, Update, Watcher};
use rig::{Rig, wait};

const PRINTER: &str = "laser";

struct Watched {
    watcher: Watcher,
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
            watcher,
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
fn an_empty_tray_after_the_last_page_is_not_told_for_a_while() {
    let (rig, id) = printing(&[]);
    let mut watched = Watched::start(&rig);
    watched.until(id, "the job", |_, j| processing(j));
    // A file of three pages: at three on paper all are out, with the job still on the printer.
    watched.watcher.file_pages(id, rig.job(id).created, 3);
    paper(&rig, 3);
    watched.until(id, "the last page", |_, j| {
        j.is_some_and(|j| j.pages_done == 3)
    });
    std::fs::write(rig.path(PRINTER).join("reasons"), "media-empty-warning").unwrap();
    let empty = |reasons: &[String]| reasons.iter().any(|r| r.starts_with("media-empty"));
    wait("CUPS to report the empty tray", || {
        rig.client()
            .printers()
            .unwrap()
            .iter()
            .any(|p| empty(&p.reasons))
    });
    let since = Instant::now();
    watched.watcher.refresh();
    watched.until(id, "the trouble", |s, _| empty(&s.printers[0].reasons));
    let held = since.elapsed();
    assert!(held > Duration::from_secs(15), "{held:?}");
}

fn empty_tray(snapshot: &Snapshot) -> bool {
    let reasons = &snapshot.printers[0].reasons;
    reasons.iter().any(|r| r.starts_with("media-empty"))
}

/// A job of `pages` pages at `seconds` a page, on a printer whose tray runs out as the last
/// sheet is fed. The watcher says nothing of the tray while the sheet prints.
fn the_last_sheet_is_no_trouble(pages: u32, seconds: u64) {
    let rig = Rig::start(&["--no-printers"]);
    rig.ipp_printer(PRINTER, &["--pages", &pages.to_string()]);
    paper(&rig, 0);
    let id = rig.send_pages(PRINTER, "Map.pdf", pages);
    let mut watched = Watched::start(&rig);
    watched.until(id, "the job", |_, j| processing(j));
    watched.watcher.file_pages(id, rig.job(id).created, pages);
    for out in 1..pages {
        std::thread::sleep(Duration::from_secs(seconds));
        paper(&rig, out);
        watched.until(id, "the next page", |s, j| {
            assert!(!empty_tray(s), "told before the last sheet");
            j.is_some_and(|j| j.pages_done == out)
        });
    }
    std::fs::write(rig.path(PRINTER).join("reasons"), "media-empty-warning").unwrap();
    let fed = Instant::now();
    wait("CUPS to report the empty tray", || {
        let printers = rig.client().printers().unwrap();
        let mut reasons = printers.iter().flat_map(|p| &p.reasons);
        reasons.any(|r| r.starts_with("media-empty"))
    });
    watched.watcher.refresh();
    std::thread::sleep(Duration::from_secs(seconds).saturating_sub(fed.elapsed()));
    paper(&rig, pages);
    watched.until(id, "the end of the job", |s, j| {
        assert!(!empty_tray(s), "told while the last sheet printed");
        j.is_none()
    });
}

#[test]
fn two_pages_at_ten_seconds_each() {
    the_last_sheet_is_no_trouble(2, 10);
}

#[test]
fn four_pages_at_ten_seconds_each() {
    the_last_sheet_is_no_trouble(4, 10);
}

#[test]
fn four_pages_at_three_seconds_each() {
    the_last_sheet_is_no_trouble(4, 3);
}

#[test]
fn a_single_page() {
    the_last_sheet_is_no_trouble(1, 10);
}

#[test]
fn a_tray_that_runs_out_in_the_middle_is_told_soon() {
    let (rig, id) = printing(&[]);
    let mut watched = Watched::start(&rig);
    watched.until(id, "the job", |_, j| processing(j));
    watched.watcher.file_pages(id, rig.job(id).created, 4);
    paper(&rig, 1);
    watched.until(id, "the first page", |_, j| {
        j.is_some_and(|j| j.pages_done == 1)
    });
    std::fs::write(rig.path(PRINTER).join("reasons"), "media-empty-warning").unwrap();
    wait("CUPS to report the empty tray", || {
        let printers = rig.client().printers().unwrap();
        let mut reasons = printers.iter().flat_map(|p| &p.reasons);
        reasons.any(|r| r.starts_with("media-empty"))
    });
    let since = Instant::now();
    watched.watcher.refresh();
    watched.until(id, "the trouble", |s, j| {
        assert!(processing(j));
        empty_tray(s)
    });
    let held = since.elapsed();
    assert!(held < Duration::from_secs(12), "{held:?}");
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

#[test]
fn a_silent_printer_holds_nothing_up_and_is_given_up() {
    let (rig, id) = printing(&["--count", "silent"]);
    let mut watched = Watched::start(&rig);
    watched.until(id, "the job", |_, j| processing(j));
    wait("the first question", || !requests(&rig, "other").is_empty());
    // A change on the server shows while a question is waiting for its answer.
    let next = rig.send_pages(PRINTER, "Menu.pdf", 1);
    let before = Instant::now();
    watched.until(id, "the second job", |s, _| {
        s.jobs.iter().any(|j| j.id == next)
    });
    assert!(before.elapsed() < Duration::from_secs(2));
    let deadline = Instant::now() + Duration::from_secs(30);
    while !watched.noted("the printer does not answer") {
        assert!(Instant::now() < deadline, "still asking");
        std::thread::sleep(Duration::from_millis(100));
    }
    assert_eq!(requests(&rig, "other"), [11, 11, 11, 11]);
    assert!(watched.counts.iter().all(|&n| n == 0));
}

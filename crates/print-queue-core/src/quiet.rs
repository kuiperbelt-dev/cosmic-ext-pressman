//! An empty tray while the last page prints.
//!
//! A printer can report `media-empty` as it feeds the last sheet of the only job: the tray is
//! empty and nothing needs paper. [`Quiet`] takes that reason out of what the watcher reports
//! for a while, so that no window, popup or notification calls it trouble.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use crate::model::{Job, JobState};
use crate::watch::Snapshot;

/// How long the job has to finish when no page after its last sheet's is uncounted and no
/// other job waits: a sheet is counted once it is out, well after it is fed.
const AFTER_LAST: Duration = Duration::from_secs(20);
/// How long the reason is held back with more than the last sheet uncounted: the count can be
/// one question behind the paper.
const BEHIND: Duration = Duration::from_secs(5);

/// A job's number and time of creation.
pub(crate) type Key = (i32, Option<i64>);

/// The reason on one printer, from when it appears until it goes.
struct Episode {
    /// The job that was printing then; `None` once the reason is to be shown.
    job: Option<Key>,
    since: Instant,
}

#[derive(Default)]
pub(crate) struct Quiet {
    printers: HashMap<String, Episode>,
}

impl Quiet {
    /// Takes `media-empty` out of the printers that need no paper yet. `file_pages` are the
    /// pages of the jobs' files, where known. Gives when to look again.
    pub fn apply(
        &mut self,
        snapshot: &mut Snapshot,
        file_pages: &HashMap<Key, u32>,
        now: Instant,
    ) -> Option<Instant> {
        let mut again: Option<Instant> = None;
        self.printers
            .retain(|name, _| snapshot.printers.iter().any(|p| &p.name == name));
        for printer in &mut snapshot.printers {
            if !printer.reasons.iter().any(|r| is_empty_tray(r)) {
                self.printers.remove(&printer.name);
                continue;
            }
            let jobs = || snapshot.jobs.iter().filter(|j| j.printer == printer.name);
            let episode = self
                .printers
                .entry(printer.name.clone())
                .or_insert_with(|| Episode {
                    job: jobs()
                        .find(|j| j.state == JobState::Processing && may_be_done(j, file_pages))
                        .map(key),
                    since: now,
                });
            let Some(ours) = episode.job else {
                continue;
            };
            let waiting = jobs().any(|j| {
                key(j) != ours && matches!(j.state, JobState::Pending | JobState::Processing)
            });
            let limit = match jobs().find(|j| key(j) == ours) {
                _ if waiting => None,
                // It left the queue: it is done.
                None => Some(AFTER_LAST),
                Some(job) if job.state == JobState::Processing => {
                    Some(if last_sheet(job, file_pages) {
                        AFTER_LAST
                    } else {
                        BEHIND
                    })
                }
                Some(_) => None,
            };
            match limit.map(|limit| episode.since + limit) {
                Some(until) if now < until => {
                    printer.reasons.retain(|r| !is_empty_tray(r));
                    again = Some(again.map_or(until, |t| t.min(until)));
                }
                _ => episode.job = None,
            }
        }
        again
    }
}

fn is_empty_tray(reason: &str) -> bool {
    reason == "media-empty" || reason.starts_with("media-empty-")
}

fn key(job: &Job) -> Key {
    (job.id, job.created)
}

/// It is known how many pages there are to be, and the printer has counted some of them or
/// there is only one sheet.
fn may_be_done(job: &Job, file_pages: &HashMap<Key, u32>) -> bool {
    let total = job.sides(file_pages.get(&key(job)).copied()).1;
    total.is_some() && (job.pages_done > 0 || last_sheet(job, file_pages))
}

/// Nothing but what is on the last sheet is uncounted.
fn last_sheet(job: &Job, file_pages: &HashMap<Key, u32>) -> bool {
    let (done, total) = job.sides(file_pages.get(&key(job)).copied());
    let on_a_sheet = if job.two_sided { 2 } else { 1 };
    total.is_some_and(|total| done.saturating_add(on_a_sheet) >= total)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Printer;

    fn job(id: i32, state: JobState, pages_done: u32) -> Job {
        Job {
            id,
            printer: "attic".into(),
            mine: true,
            state,
            pages_done,
            copies: 1,
            ..Default::default()
        }
    }

    fn snapshot(reasons: &[&str], jobs: Vec<Job>) -> Snapshot {
        Snapshot {
            printers: vec![Printer {
                name: "attic".into(),
                reasons: reasons.iter().map(|r| r.to_string()).collect(),
                ..Default::default()
            }],
            jobs,
        }
    }

    const EMPTY: &str = "media-empty-warning";

    struct Case {
        quiet: Quiet,
        pages: HashMap<Key, u32>,
        start: Instant,
    }

    impl Case {
        /// Job 1 has a file of four pages.
        fn new() -> Case {
            Case {
                quiet: Quiet::default(),
                pages: HashMap::from([((1, None), 4)]),
                start: Instant::now(),
            }
        }

        /// The reasons left `after` seconds, and in how many seconds to look again.
        fn at(
            &mut self,
            after: u64,
            reasons: &[&str],
            jobs: Vec<Job>,
        ) -> (Vec<String>, Option<u64>) {
            let now = self.start + Duration::from_secs(after);
            let mut snapshot = snapshot(reasons, jobs);
            let again = self.quiet.apply(&mut snapshot, &self.pages, now);
            (
                snapshot.printers.remove(0).reasons,
                again.map(|t| (t - now).as_secs()),
            )
        }
    }

    fn printing(done: u32) -> Vec<Job> {
        vec![job(1, JobState::Processing, done)]
    }

    fn hidden(seconds: u64) -> (Vec<String>, Option<u64>) {
        (vec![], Some(seconds))
    }

    fn shown() -> (Vec<String>, Option<u64>) {
        (vec![EMPTY.into()], None)
    }

    #[test]
    fn held_back_for_twenty_seconds_after_the_last_page() {
        let mut c = Case::new();
        assert_eq!(c.at(0, &[EMPTY], printing(4)), hidden(20));
        // The job is done and gone.
        assert_eq!(c.at(1, &[EMPTY], vec![]), hidden(19));
        assert_eq!(c.at(19, &[EMPTY], vec![]), hidden(1));
        assert_eq!(c.at(20, &[EMPTY], vec![]), shown());
    }

    #[test]
    fn shown_at_once_when_another_job_needs_paper() {
        let mut c = Case::new();
        c.at(0, &[EMPTY], printing(4));
        let next = vec![job(2, JobState::Pending, 0)];
        assert_eq!(c.at(3, &[EMPTY], next), shown());
        // And it stays shown when that job is taken back.
        assert_eq!(c.at(4, &[EMPTY], vec![]), shown());

        let mut c = Case::new();
        let both = vec![
            job(1, JobState::Processing, 4),
            job(2, JobState::Pending, 0),
        ];
        assert_eq!(c.at(0, &[EMPTY], both), shown());
        // A held job needs none.
        let mut c = Case::new();
        let both = vec![job(1, JobState::Processing, 4), job(2, JobState::Held, 0)];
        assert_eq!(c.at(0, &[EMPTY], both), hidden(20));
    }

    #[test]
    fn an_uncounted_last_sheet_gets_the_time_to_finish() {
        // The tray is empty once the last sheet is fed, one short of the count.
        for (file, done) in [(4, 3), (2, 1), (1, 0)] {
            let mut c = Case::new();
            c.pages.insert((1, None), file);
            assert_eq!(c.at(0, &[EMPTY], printing(done)), hidden(20), "{file}");
            assert_eq!(c.at(19, &[EMPTY], printing(done)), hidden(1), "{file}");
            assert_eq!(c.at(20, &[EMPTY], printing(done)), shown(), "{file}");
        }
    }

    #[test]
    fn the_last_sheet_holds_two_sides_when_printed_on_both() {
        let both_sides = |done| {
            let mut job = job(1, JobState::Processing, done);
            job.two_sided = true;
            vec![job]
        };
        assert_eq!(Case::new().at(0, &[EMPTY], both_sides(2)), hidden(20));
        assert_eq!(Case::new().at(0, &[EMPTY], both_sides(1)), hidden(5));
    }

    #[test]
    fn an_uncounted_last_sheet_is_told_when_another_job_waits() {
        let mut c = Case::new();
        c.pages.insert((1, None), 1);
        let both = vec![
            job(1, JobState::Processing, 0),
            job(2, JobState::Pending, 0),
        ];
        assert_eq!(c.at(0, &[EMPTY], both), shown());
    }

    #[test]
    fn pages_still_to_come_are_waited_for_only_briefly() {
        let mut c = Case::new();
        assert_eq!(c.at(0, &[EMPTY], printing(2)), hidden(5));
        assert_eq!(c.at(4, &[EMPTY], printing(4)), hidden(16));
        assert_eq!(c.at(8, &[EMPTY], printing(4)), hidden(12));

        let mut c = Case::new();
        c.at(0, &[EMPTY], printing(2));
        assert_eq!(c.at(5, &[EMPTY], printing(2)), shown());
        // Once shown it is not taken back, however the job ends.
        assert_eq!(c.at(6, &[EMPTY], vec![]), shown());
    }

    #[test]
    fn a_job_put_back_in_line_needs_paper() {
        let mut c = Case::new();
        c.at(0, &[EMPTY], printing(3));
        assert_eq!(
            c.at(1, &[EMPTY], vec![job(1, JobState::Pending, 3)]),
            shown()
        );
    }

    #[test]
    fn without_a_count_or_a_total_it_is_trouble_at_once() {
        assert_eq!(Case::new().at(0, &[EMPTY], printing(0)), shown());
        let mut c = Case::new();
        c.pages.clear();
        assert_eq!(c.at(0, &[EMPTY], printing(4)), shown());
        // What is learned later does not hide it again.
        c.pages.insert((1, None), 4);
        assert_eq!(c.at(1, &[EMPTY], printing(4)), shown());
        assert_eq!(Case::new().at(0, &[EMPTY], vec![]), shown());
    }

    #[test]
    fn a_tray_filled_and_emptied_again_starts_over() {
        let mut c = Case::new();
        c.at(0, &[EMPTY], printing(2));
        assert_eq!(c.at(5, &[EMPTY], printing(2)), shown());
        assert_eq!(c.at(6, &[], printing(2)), (vec![], None));
        assert_eq!(c.at(7, &[EMPTY], printing(4)), hidden(20));
    }

    #[test]
    fn other_reasons_stay() {
        let mut c = Case::new();
        let (left, _) = c.at(0, &["media-jam-error", EMPTY, "media-needed"], printing(4));
        assert_eq!(left, ["media-jam-error", "media-needed"]);
    }
}

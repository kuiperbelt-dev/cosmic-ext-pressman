//! What the small window shows while this user's jobs print: when it opens, which jobs it
//! follows, what it says at the end, and what keeps it shut. How it looks is in `applet/`.

use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

use pressman_core::words::PrinterStatus;
use pressman_core::{Job, JobState, Printer};

use crate::model::{Model, Row};
use crate::popup::Section;

/// A job has to wait or print this long before the window opens for it.
pub const AFTER: Duration = Duration::from_secs(1);
/// Jobs shown; the rest are counted in one line.
pub const ROWS: usize = 4;
/// How long "Printed" stays.
pub const DONE_FOR: Duration = Duration::from_secs(4);

/// The job that was printed last.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Done {
    pub id: i32,
    pub title: String,
    pub pages: Option<u32>,
    /// The printer's name to show.
    pub printer: String,
}

#[derive(Debug, Default)]
pub struct Small {
    /// The first list has been taken in.
    started: bool,
    /// Never opened for: held when the applet started, or followed by a window of Pressman.
    ignored: BTreeSet<i32>,
    /// Waiting or printing and not yet shown, since when.
    due: BTreeMap<i32, Instant>,
    /// The jobs the window shows while they are in the queue.
    tracked: BTreeSet<i32>,
    /// Shown jobs that have left the queue, until it is known how they ended.
    leaving: Vec<Job>,
    /// Shown jobs that could not be printed.
    failed: Vec<Job>,
    /// The last shown job that was printed.
    printed: Option<Done>,
    /// The jobs that were shown when the window was closed; it stays shut while one is left.
    dismissed: BTreeSet<i32>,
    sections: Vec<Section>,
    more: usize,
    /// Numbers the "Printed" endings, so that the timer of an earlier one ends no later one.
    pub endings: u64,
    ending: bool,
}

fn active(job: &Job) -> bool {
    job.mine && matches!(job.state, JobState::Pending | JobState::Processing)
}

fn jobs(model: &Model) -> impl Iterator<Item = &Job> {
    model.printers.iter().flat_map(|p| model.listed(&p.name))
}

impl Small {
    /// Takes in what the model has at `now`. `followed` tells whether a window of Pressman is
    /// in use. `held`: the pointer is on the window, so no row
    /// appears or goes.
    pub fn refresh(
        &mut self,
        model: &Model,
        now: Instant,
        followed: impl FnOnce() -> bool,
        held: bool,
    ) {
        if model.printers.is_empty() {
            return self.forget();
        }
        if !self.started {
            self.started = true;
            let held = jobs(model).filter(|j| j.mine && j.state == JobState::Held);
            self.ignored = held.map(|j| j.id).collect();
        }
        let queued: BTreeSet<i32> = jobs(model).map(|j| j.id).collect();
        let waiting: BTreeSet<i32> = jobs(model).filter(|j| active(j)).map(|j| j.id).collect();
        self.ignored.retain(|id| queued.contains(id));
        self.dismissed.retain(|id| queued.contains(id));
        self.due.retain(|id, _| waiting.contains(id));
        for &id in &waiting {
            if !self.ignored.contains(&id) && !self.tracked.contains(&id) {
                self.due.entry(id).or_insert(now);
            }
        }
        if !self.dismissed.is_empty() {
            self.due.clear();
        }
        let open = self.is_open();
        let ripe = self.due.values().any(|&since| now - since >= AFTER);
        if !open && ripe && followed() {
            self.ignored
                .extend(std::mem::take(&mut self.due).into_keys());
        } else if open || ripe {
            self.tracked
                .extend(std::mem::take(&mut self.due).into_keys());
        }
        self.settle(model, &queued);
        self.rows(model, held);
    }

    /// Follows the shown jobs that have left the queue to their end.
    fn settle(&mut self, model: &Model, queued: &BTreeSet<i32>) {
        let gone: Vec<i32> = self
            .tracked
            .iter()
            .copied()
            .filter(|id| !queued.contains(id))
            .collect();
        for id in gone {
            self.tracked.remove(&id);
            // One still on the server's list was deleted here.
            let shown = self.sections.iter().flat_map(|s| &s.rows);
            let was = shown.map(|r| &r.job).find(|j| j.id == id);
            if let Some(job) = was
                && model.latest(id).is_none_or(|j| j.state.is_finished())
            {
                self.leaving.push(job.clone());
            }
        }
    }

    /// How the jobs that left ended, after the finished jobs have been read.
    pub fn resolve(&mut self, model: &Model, pages: impl Fn(&Job) -> Option<u32>) {
        for was in std::mem::take(&mut self.leaving) {
            let Some(job) = model.latest(was.id) else {
                continue;
            };
            match job.state {
                JobState::Completed => {
                    let printer = model.printers.iter().find(|p| p.name == job.printer);
                    self.printed = Some(Done {
                        id: job.id,
                        title: crate::words::job_title(job),
                        pages: was.sides(pages(&was)).1,
                        printer: printer.map_or_else(|| job.printer.clone(), |p| p.title.clone()),
                    });
                }
                JobState::Aborted => self.failed.push(job.clone()),
                JobState::Canceled => {}
                // The list was read before the job left it.
                _ => self.leaving.push(was),
            }
        }
    }

    fn rows(&mut self, model: &Model, held: bool) {
        // The rows stay until it is known how the last jobs ended.
        if self.tracked.is_empty() && self.failed.is_empty() && !self.leaving.is_empty() {
            return;
        }
        if held && !self.sections.is_empty() {
            for section in &mut self.sections {
                crate::popup::follow(section, model);
            }
        } else {
            let mut room = ROWS;
            self.sections.clear();
            // A printer that needs someone comes first: it must not end up among the "more".
            let mut printers: Vec<&Printer> = model.printers.iter().collect();
            printers.sort_by_key(|p| {
                !matches!(
                    PrinterStatus::of(p),
                    PrinterStatus::Trouble(_) | PrinterStatus::NotConnected
                )
            });
            for printer in printers {
                let rows: Vec<Row> = model
                    .listed(&printer.name)
                    .filter(|j| self.tracked.contains(&j.id))
                    .take(room)
                    .map(|job| Row {
                        job: job.clone(),
                        gone: false,
                    })
                    .collect();
                room -= rows.len();
                let mut rows = rows;
                for job in self.failed.iter().filter(|j| j.printer == printer.name) {
                    if room > 0 {
                        room -= 1;
                        rows.push(Row {
                            job: job.clone(),
                            gone: true,
                        });
                    }
                }
                if !rows.is_empty() {
                    self.sections.push(Section {
                        printer: printer.name.clone(),
                        rows,
                        more: None,
                    });
                }
            }
        }
        let shown = self.sections.iter().flat_map(|s| &s.rows);
        let shown = shown.filter(|r| !r.gone || r.job.state == JobState::Aborted);
        self.more = (self.tracked.len() + self.failed.len()).saturating_sub(shown.count());
        // "Printed" once nothing is left to show.
        let ending = self.tracked.is_empty() && self.failed.is_empty() && self.printed.is_some();
        if ending && !self.ending {
            self.endings += 1;
        }
        self.ending = ending;
    }

    pub fn is_open(&self) -> bool {
        !self.tracked.is_empty()
            || !self.leaving.is_empty()
            || !self.failed.is_empty()
            || self.printed.is_some()
    }

    /// The window says "Printed".
    pub fn done(&self) -> Option<&Done> {
        self.printed.as_ref().filter(|_| self.ending)
    }

    pub fn sections(&self) -> &[Section] {
        &self.sections
    }

    /// The jobs without a row.
    pub fn more(&self) -> usize {
        self.more
    }

    /// The jobs the window counts.
    pub fn count(&self) -> usize {
        self.tracked.len() + self.failed.len()
    }

    /// Every job the window still has something to say about.
    pub fn jobs(&self) -> impl Iterator<Item = &Job> {
        let shown = self.sections.iter().flat_map(|s| &s.rows).map(|r| &r.job);
        shown.chain(&self.leaving)
    }

    pub fn wants_finished(&self) -> bool {
        !self.leaving.is_empty()
    }

    /// The window shows, or is about to show, a job on `printer`.
    pub fn covers(&self, model: &Model, printer: &str, followed: impl Fn() -> bool) -> bool {
        self.sections.iter().any(|s| s.printer == printer)
            || model
                .listed(printer)
                .any(|j| self.due.contains_key(&j.id) && !followed())
    }

    /// A job is waiting for the window to open.
    pub fn is_waiting(&self) -> bool {
        !self.due.is_empty() && !self.is_open()
    }

    /// "Printed" has been there long enough.
    pub fn end(&mut self) {
        self.printed = None;
        self.ending = false;
        self.sections.clear();
    }

    /// Closed by the person.
    pub fn close(&mut self) {
        self.dismissed = std::mem::take(&mut self.tracked);
        self.due.clear();
        self.leaving.clear();
        self.failed.clear();
        self.end();
    }

    /// The server is gone, or there is no printer.
    pub fn forget(&mut self) {
        let endings = self.endings;
        let dismissed = std::mem::take(&mut self.dismissed);
        let ignored = std::mem::take(&mut self.ignored);
        *self = Small {
            started: self.started,
            endings,
            dismissed,
            ignored,
            ..Small::default()
        };
    }
}

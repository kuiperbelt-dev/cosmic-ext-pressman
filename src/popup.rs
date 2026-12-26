//! What the panel applet shows, apart from how it looks: the icon on the panel, and the lines of
//! the popup.

use print_queue_core::words::{JobStatus, PrinterStatus};
use print_queue_core::{Job, Printer};

use crate::model::{Model, Row, how_far, progress};
use crate::settings::Icon;

/// Jobs listed for a printer; the rest are counted in one line.
pub const ROWS: usize = 5;

/// One printer of the popup.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Section {
    /// The queue name.
    pub printer: String,
    pub rows: Vec<Row>,
    /// The jobs without a row, when there is a line for them.
    pub more: Option<usize>,
}

#[derive(Debug, Default)]
pub struct Popup {
    pub sections: Vec<Section>,
}

impl Popup {
    /// Brings the lines up to what `model` has. While `held`, no line appears or goes: a job
    /// that left stays as a row without controls, and a new one is only counted.
    pub fn refresh(&mut self, model: &Model, held: bool) {
        if held && !self.sections.is_empty() {
            for section in &mut self.sections {
                follow(section, model);
            }
            return;
        }
        self.sections = model
            .printers
            .iter()
            .filter_map(|printer| section(model, &printer.name))
            .collect();
    }

    /// A row has left the queue, so how it ended has to be read.
    pub fn wants_finished(&self) -> bool {
        self.sections.iter().any(|s| s.rows.iter().any(|r| r.gone))
    }

    pub fn jobs(&self) -> impl Iterator<Item = &Job> {
        self.sections
            .iter()
            .flat_map(|s| s.rows.iter().map(|r| &r.job))
    }
}

fn section(model: &Model, printer: &str) -> Option<Section> {
    let listed: Vec<&Job> = model.listed(printer).collect();
    let rows: Vec<Row> = listed
        .iter()
        .enumerate()
        // A deletion that can be taken back keeps its row wherever it is in the queue.
        .filter(|(n, job)| *n < ROWS || model.pending(job.id).is_some())
        .map(|(_, job)| Row {
            job: (*job).clone(),
            gone: false,
        })
        .collect();
    let more = listed.len() - rows.len();
    (!rows.is_empty()).then(|| Section {
        printer: printer.into(),
        rows,
        more: (more > 0).then_some(more),
    })
}

fn follow(section: &mut Section, model: &Model) {
    let listed: Vec<&Job> = model.listed(&section.printer).collect();
    for row in &mut section.rows {
        match listed.iter().find(|j| j.id == row.job.id) {
            Some(&job) => {
                row.job = job.clone();
                row.gone = false;
            }
            None => row.gone = true,
        }
    }
    if let Some(more) = &mut section.more {
        let shown = section.rows.iter().filter(|r| !r.gone).count();
        *more = listed.len() - shown;
    }
}

/// What the badge on the icon says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Badge {
    /// The jobs waiting or printing.
    Count(usize),
    /// Every printer with jobs is paused.
    Paused,
    /// A printer with jobs needs someone.
    Trouble,
}

/// The icon on the panel.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Face {
    pub badge: Option<Badge>,
    /// How far the job on the printer is, when its pages can be counted.
    pub bar: Option<f32>,
}

/// `None` for no icon at all. `pages` gives the pages of a job's file, when known.
pub fn face(model: &Model, icon: Icon, pages: impl Fn(&Job) -> Option<u32>) -> Option<Face> {
    let busy: Vec<(&Printer, Vec<&Job>)> = model
        .printers
        .iter()
        .map(|p| (p, model.queued(&p.name).collect::<Vec<_>>()))
        .filter(|(_, jobs)| !jobs.is_empty())
        .collect();
    let count: usize = busy.iter().map(|(_, jobs)| jobs.len()).sum();
    if count == 0 {
        return (icon == Icon::Always).then_some(Face {
            badge: None,
            bar: None,
        });
    }
    let troubled = busy
        .iter()
        .find(|(p, _)| matches!(PrinterStatus::of(p), PrinterStatus::Trouble(_)));
    let paused = busy
        .iter()
        .all(|(p, _)| PrinterStatus::of(p) == PrinterStatus::Paused);
    let badge = if troubled.is_some() {
        Badge::Trouble
    } else if paused {
        Badge::Paused
    } else {
        Badge::Count(count)
    };
    // The job that was on the troubled printer, else the one being printed.
    let on_printer = match troubled {
        Some((p, jobs)) => jobs.iter().find(|j| j.pages_done > 0).map(|j| (*p, *j)),
        None => busy.iter().find_map(|(p, jobs)| {
            let printing =
                |j: &&&Job| matches!(JobStatus::of(j, Some(p)), JobStatus::Printing { .. });
            jobs.iter().find(printing).map(|j| (*p, *j))
        }),
    };
    let bar = on_printer
        .filter(|_| badge != Badge::Paused)
        .and_then(|(p, job)| {
            let (status, done, total) = how_far(job, Some(p), pages(job));
            progress(status, done, total)
        });
    Some(Face {
        badge: Some(badge),
        bar,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::tests::{ALL, job, printer};
    use print_queue_core::{JobState, PrinterState, Snapshot};

    fn model(jobs: Vec<Job>) -> Model {
        let mut model = Model::default();
        model.update(Snapshot {
            printers: vec![printer("attic", ALL), printer("den", ALL)],
            jobs,
        });
        model
    }

    fn update(m: &mut Model, jobs: Vec<Job>) {
        let printers = m.printers.clone();
        m.update(Snapshot { printers, jobs });
    }

    fn waiting(ids: std::ops::RangeInclusive<i32>, printer: &str) -> Vec<Job> {
        ids.map(|id| job(id, printer, JobState::Pending)).collect()
    }

    /// Each section as its printer, its rows (negative when gone) and its line for the rest.
    fn shape(popup: &Popup) -> Vec<(&str, Vec<i32>, Option<usize>)> {
        popup
            .sections
            .iter()
            .map(|s| {
                let rows = s.rows.iter();
                let rows = rows.map(|r| if r.gone { -r.job.id } else { r.job.id });
                (s.printer.as_str(), rows.collect(), s.more)
            })
            .collect()
    }

    #[test]
    fn a_printer_with_jobs_gets_five_rows_and_a_count_of_the_rest() {
        let mut jobs = waiting(1..=7, "den");
        jobs.extend(waiting(8..=8, "attic"));
        let m = model(jobs);
        let mut popup = Popup::default();
        popup.refresh(&m, false);
        assert_eq!(
            shape(&popup),
            [
                ("attic", vec![8], None),
                ("den", vec![1, 2, 3, 4, 5], Some(2))
            ]
        );
    }

    #[test]
    fn under_the_pointer_no_line_appears_or_goes() {
        let mut jobs = waiting(1..=2, "attic");
        jobs.extend(waiting(11..=16, "den"));
        let mut m = model(jobs);
        let mut popup = Popup::default();
        popup.refresh(&m, true);
        // Job 1 left, job 3 is new on the first printer, two left and one came on the second.
        let mut jobs = waiting(2..=3, "attic");
        jobs.extend(waiting(13..=17, "den"));
        update(&mut m, jobs);
        popup.refresh(&m, true);
        assert_eq!(
            shape(&popup),
            [
                ("attic", vec![-1, 2], None),
                ("den", vec![-11, -12, 13, 14, 15], Some(2))
            ]
        );
        assert!(popup.wants_finished());
        // A printer whose jobs have all left keeps its place.
        update(&mut m, waiting(13..=17, "den"));
        popup.refresh(&m, true);
        assert_eq!(shape(&popup)[0], ("attic", vec![-1, -2], None));
        popup.refresh(&m, false);
        assert_eq!(shape(&popup), [("den", vec![13, 14, 15, 16, 17], None)]);
        assert!(!popup.wants_finished());
    }

    #[test]
    fn a_deletion_keeps_its_row_until_it_is_final() {
        let mut m = model(waiting(1..=7, "attic"));
        let mut popup = Popup::default();
        popup.refresh(&m, false);
        m.delete(&[2]);
        popup.refresh(&m, false);
        assert_eq!(shape(&popup), [("attic", vec![1, 2, 3, 4, 5], Some(2))]);
        // Jobs sent ahead of it push it past the fifth place, and its row stays.
        let mut jobs = waiting(8..=12, "attic");
        jobs.extend(waiting(1..=7, "attic"));
        update(&mut m, jobs);
        popup.refresh(&m, false);
        assert_eq!(
            shape(&popup),
            [("attic", vec![8, 9, 10, 11, 12, 2], Some(6))]
        );
        m.commit();
        popup.refresh(&m, false);
        assert_eq!(shape(&popup), [("attic", vec![8, 9, 10, 11, 12], Some(6))]);
    }

    fn pages(_: &Job) -> Option<u32> {
        Some(8)
    }

    fn printing(id: i32, printer: &str, pages_done: u32) -> Job {
        Job {
            pages_done,
            ..job(id, printer, JobState::Processing)
        }
    }

    fn with(m: &mut Model, name: &str, state: PrinterState, reasons: &[&str]) {
        let p = m.printers.iter_mut().find(|p| p.name == name).unwrap();
        p.state = state;
        p.reasons = reasons.iter().map(|r| r.to_string()).collect();
    }

    #[test]
    fn the_icon_shows_only_with_jobs_unless_asked_for_always() {
        let m = model(vec![]);
        assert_eq!(face(&m, Icon::WhilePrinting, pages), None);
        let plain = Face {
            badge: None,
            bar: None,
        };
        assert_eq!(face(&m, Icon::Always, pages), Some(plain));
    }

    #[test]
    fn the_badge_counts_jobs_and_the_bar_follows_the_printer() {
        let mut jobs = waiting(2..=4, "attic");
        jobs.push(printing(1, "den", 2));
        let m = model(jobs);
        let shown = face(&m, Icon::WhilePrinting, pages).unwrap();
        assert_eq!(shown.badge, Some(Badge::Count(4)));
        assert_eq!(shown.bar, Some(0.25));
        assert_eq!(face(&m, Icon::WhilePrinting, |_| None).unwrap().bar, None);
    }

    #[test]
    fn a_deleted_job_is_not_counted() {
        let mut m = model(waiting(1..=2, "attic"));
        m.delete(&[1]);
        let shown = face(&m, Icon::WhilePrinting, pages).unwrap();
        assert_eq!(shown.badge, Some(Badge::Count(1)));
        m.delete(&[2]);
        assert_eq!(face(&m, Icon::WhilePrinting, pages), None);
    }

    #[test]
    fn paused_only_when_every_printer_with_jobs_is() {
        let mut m = model(waiting(1..=2, "attic"));
        with(&mut m, "attic", PrinterState::Stopped, &["paused"]);
        let badge = |m: &Model| face(m, Icon::WhilePrinting, pages).unwrap().badge;
        // The other printer has no jobs, and is not asked.
        assert_eq!(badge(&m), Some(Badge::Paused));
        let mut jobs = waiting(1..=2, "attic");
        jobs.push(job(3, "den", JobState::Pending));
        update(&mut m, jobs);
        with(&mut m, "attic", PrinterState::Stopped, &["paused"]);
        assert_eq!(badge(&m), Some(Badge::Count(3)));
    }

    #[test]
    fn trouble_wins_and_keeps_the_bar_of_the_job_it_stopped() {
        let mut jobs = vec![printing(1, "attic", 1), printing(2, "den", 6)];
        jobs[1].id = 2;
        let mut m = model(jobs);
        with(
            &mut m,
            "den",
            PrinterState::Printing,
            &["media-empty-error"],
        );
        let shown = face(&m, Icon::WhilePrinting, pages).unwrap();
        assert_eq!(shown.badge, Some(Badge::Trouble));
        assert_eq!(shown.bar, Some(0.75));
        // Trouble of a printer with nothing to print is no badge.
        update(&mut m, vec![printing(1, "attic", 1)]);
        with(&mut m, "den", PrinterState::Idle, &["media-empty-error"]);
        let shown = face(&m, Icon::WhilePrinting, pages).unwrap();
        assert_eq!(shown.badge, Some(Badge::Count(1)));
    }
}

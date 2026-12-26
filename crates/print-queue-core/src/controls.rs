//! Which controls a row or a printer gets. A control is offered only when the printer lists
//! the operation behind it.

use crate::model::{Job, JobState, Printer, PrinterState, op};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct JobControls {
    pub hold: bool,
    pub release: bool,
    pub delete: bool,
    /// Move up, move down and print next.
    pub reorder: bool,
    pub print_again: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PrinterControls {
    pub pause: bool,
    pub resume: bool,
}

pub fn job_controls(job: &Job, printer: &Printer) -> JobControls {
    let has = |code| printer.operations.has(code);
    let waiting = matches!(job.state, JobState::Pending | JobState::Held);
    let queued = !job.state.is_finished();
    JobControls {
        hold: queued && job.state != JobState::Held && has(op::HOLD_JOB),
        release: job.state == JobState::Held && has(op::RELEASE_JOB),
        delete: queued && has(op::CANCEL_JOB),
        reorder: waiting && has(op::SET_JOB_ATTRIBUTES),
        print_again: !queued && job.file_kept && has(op::RESTART_JOB),
    }
}

pub fn printer_controls(printer: &Printer) -> PrinterControls {
    let stopped = printer.state == PrinterState::Stopped;
    PrinterControls {
        pause: !stopped && printer.operations.has(op::PAUSE_PRINTER),
        resume: stopped && printer.operations.has(op::RESUME_PRINTER),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Operations;

    fn printer(codes: &[u16]) -> Printer {
        Printer {
            operations: Operations(codes.iter().copied().collect()),
            ..Default::default()
        }
    }

    const ALL: &[u16] = &[0x08, 0x0C, 0x0D, 0x0E, 0x10, 0x11, 0x14];

    fn job(state: JobState) -> Job {
        Job {
            state,
            file_kept: true,
            ..Default::default()
        }
    }

    fn names(c: JobControls) -> Vec<&'static str> {
        [
            (c.hold, "hold"),
            (c.release, "release"),
            (c.delete, "delete"),
            (c.reorder, "reorder"),
            (c.print_again, "again"),
        ]
        .into_iter()
        .filter_map(|(on, name)| on.then_some(name))
        .collect()
    }

    #[test]
    fn by_job_state() {
        let p = printer(ALL);
        let of = |state| names(job_controls(&job(state), &p));
        assert_eq!(of(JobState::Pending), ["hold", "delete", "reorder"]);
        assert_eq!(of(JobState::Held), ["release", "delete", "reorder"]);
        assert_eq!(of(JobState::Processing), ["hold", "delete"]);
        assert_eq!(of(JobState::Completed), ["again"]);
        assert_eq!(of(JobState::Canceled), ["again"]);
        let gone = Job {
            file_kept: false,
            ..job(JobState::Completed)
        };
        assert!(names(job_controls(&gone, &p)).is_empty());
    }

    #[test]
    fn only_listed_operations_are_offered() {
        let none = printer(&[]);
        for state in [JobState::Pending, JobState::Held, JobState::Completed] {
            assert!(names(job_controls(&job(state), &none)).is_empty());
        }
        // Each operation alone gives its own control and no other.
        assert_eq!(
            names(job_controls(&job(JobState::Pending), &printer(&[0x0C]))),
            ["hold"]
        );
        assert_eq!(
            names(job_controls(&job(JobState::Held), &printer(&[0x0D]))),
            ["release"]
        );
        assert_eq!(
            names(job_controls(&job(JobState::Pending), &printer(&[0x08]))),
            ["delete"]
        );
        assert_eq!(
            names(job_controls(&job(JobState::Pending), &printer(&[0x14]))),
            ["reorder"]
        );
        assert_eq!(
            names(job_controls(&job(JobState::Aborted), &printer(&[0x0E]))),
            ["again"]
        );
        assert_eq!(printer_controls(&none), PrinterControls::default());
    }

    #[test]
    fn pause_or_resume() {
        let mut p = printer(ALL);
        assert_eq!(
            printer_controls(&p),
            PrinterControls {
                pause: true,
                resume: false
            }
        );
        p.state = PrinterState::Stopped;
        assert_eq!(
            printer_controls(&p),
            PrinterControls {
                pause: false,
                resume: true
            }
        );
    }
}

//! The words for what the core tells apart.

use pressman_core::Job;
use pressman_core::words::{JobStatus, PrinterStatus, Trouble};

use crate::fl;

pub fn trouble(trouble: Trouble) -> String {
    match trouble {
        Trouble::PaperJam => fl!("trouble-paper-jam"),
        Trouble::OutOfPaper => fl!("trouble-out-of-paper"),
        Trouble::OutOfInk => fl!("trouble-out-of-ink"),
        Trouble::DoorOpen => fl!("trouble-door-open"),
        Trouble::OutputFull => fl!("trouble-output-full"),
        Trouble::Offline => fl!("trouble-offline"),
        Trouble::FilterMissing => fl!("trouble-filter-missing"),
        Trouble::Other => fl!("trouble-other"),
    }
}

/// What to do about a trouble, or the trouble itself where nothing more can be said.
pub fn hint(of: Trouble) -> String {
    match of {
        Trouble::PaperJam => fl!("small-hint-paper-jam"),
        Trouble::OutOfPaper => fl!("small-hint-out-of-paper"),
        Trouble::OutOfInk => fl!("small-hint-out-of-ink"),
        Trouble::DoorOpen => fl!("small-hint-door-open"),
        Trouble::OutputFull => fl!("small-hint-output-full"),
        Trouble::Offline => fl!("small-hint-offline"),
        Trouble::FilterMissing | Trouble::Other => trouble(of),
    }
}

pub fn printer_status(status: PrinterStatus) -> String {
    match status {
        PrinterStatus::Ready => fl!("status-ready"),
        PrinterStatus::Printing => fl!("status-printing"),
        PrinterStatus::Paused => fl!("status-paused"),
        PrinterStatus::NotConnected => fl!("status-not-connected"),
        PrinterStatus::Trouble(t) => trouble(t),
    }
}

/// `total` is the number of pages in the file, when it could be counted.
pub fn job_status(status: JobStatus, total: Option<u32>) -> String {
    match status {
        JobStatus::Waiting => fl!("status-waiting"),
        JobStatus::Held => fl!("status-held"),
        JobStatus::StartsOver => fl!("status-starts-over"),
        JobStatus::Printing { pages_done: 0 } => fl!("status-printing"),
        JobStatus::Printing { pages_done } => match total {
            Some(total) if total >= pages_done => {
                fl!("status-page-of", page = pages_done, total = total)
            }
            _ => fl!("status-page", page = pages_done),
        },
        JobStatus::Trouble(t) => trouble(t),
        JobStatus::CannotPrint => fl!("status-cannot-print"),
        JobStatus::Stopped | JobStatus::Failed => fl!("status-could-not-print"),
        JobStatus::Interrupted => fl!("status-stopped"),
        JobStatus::Moved => fl!("status-moved"),
        JobStatus::Finished => fl!("status-finished"),
        JobStatus::Deleted => fl!("status-deleted"),
    }
}

/// The title of a row: the job's, or what stands in for one the server hides.
pub fn job_title(job: &Job) -> String {
    job.title.clone().unwrap_or_else(|| fl!("other-job"))
}

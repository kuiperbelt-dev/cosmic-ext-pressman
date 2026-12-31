//! What the server says about printers and jobs.

use std::collections::BTreeSet;

use crate::kind::{Kind, Machine, Marks};

/// IPP operation codes a printer may list in `operations-supported`.
pub mod op {
    pub const CANCEL_JOB: u16 = 0x0008;
    pub const HOLD_JOB: u16 = 0x000C;
    pub const RELEASE_JOB: u16 = 0x000D;
    pub const RESTART_JOB: u16 = 0x000E;
    pub const PAUSE_PRINTER: u16 = 0x0010;
    pub const RESUME_PRINTER: u16 = 0x0011;
    pub const SET_JOB_ATTRIBUTES: u16 = 0x0014;
    /// CUPS-Move-Job.
    pub const MOVE_JOB: u16 = 0x400D;
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Operations(pub BTreeSet<u16>);

impl Operations {
    pub fn has(&self, code: u16) -> bool {
        self.0.contains(&code)
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum PrinterState {
    #[default]
    Idle,
    Printing,
    Stopped,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum JobState {
    #[default]
    Pending,
    Held,
    Processing,
    Stopped,
    Canceled,
    Aborted,
    Completed,
}

impl JobState {
    /// The job has left the queue.
    pub fn is_finished(self) -> bool {
        matches!(
            self,
            JobState::Canceled | JobState::Aborted | JobState::Completed
        )
    }
}

/// One ink, toner or other supply.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Supply {
    pub name: String,
    /// `#RRGGBB`, when the printer names one color.
    pub color: Option<String>,
    /// Percent left, when the printer knows it.
    pub level: Option<u8>,
    pub low: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Printer {
    /// The queue name, which requests use.
    pub name: String,
    /// CUPS made it for a job sent to an announced printer, and removes it by itself.
    pub temporary: bool,
    /// The name to show: the description if there is one, else the queue name.
    pub title: String,
    pub state: PrinterState,
    /// `printer-state-reasons` without `none`.
    pub reasons: Vec<String>,
    pub operations: Operations,
    pub supplies: Vec<Supply>,
    /// The default paper, as an IPP media name such as `na_letter_8.5x11in`.
    pub paper: Option<String>,
    /// What sort of machine it is.
    pub kind: Kind,
    /// What it is made of.
    pub machine: Machine,
    /// Ink or toner, where either is known.
    pub marks: Option<Marks>,
    /// The server lists the kinds of file the queue takes, and PDF is not one.
    pub no_pdf: bool,
    /// What `printer-state-message` says, without the notes of a connection going well.
    pub message: Option<String>,
    /// The server's last attempt did not reach or find the printer.
    pub unreachable: bool,
    /// The server is connecting to the printer and has not said how that ended.
    pub connecting: bool,
    /// `printer-location`, where someone has filled it in.
    pub location: Option<String>,
    /// Where the server sends to: `device-uri` without any name or password in it.
    pub address: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Job {
    pub id: i32,
    /// Queue name of the printer.
    pub printer: String,
    /// Missing when the server hides it (another user's job).
    pub title: Option<String>,
    pub user: Option<String>,
    /// Sent by the user this client acts as.
    pub mine: bool,
    pub state: JobState,
    pub reasons: Vec<String>,
    /// 1 to 100; higher prints earlier.
    pub priority: i32,
    pub size_bytes: Option<u64>,
    /// Page sides done. [`crate::Client`] gives CUPS's number, which counts pages as they are
    /// prepared; a [`crate::Watcher`] replaces it, for a job on a printer, with what the
    /// printer itself says, and 0 where it says nothing.
    pub pages_done: u32,
    pub copies: u32,
    /// Document pages on one side of a sheet.
    pub number_up: u32,
    pub two_sided: bool,
    /// Only some of the document's pages are printed.
    pub page_ranges: bool,
    /// Seconds since 1970.
    pub created: Option<i64>,
    pub completed: Option<i64>,
    pub format: Option<String>,
    /// Files in the job; 0 when the server does not say.
    pub documents: u32,
    /// The server still has the file, so the job can be printed again.
    pub file_kept: bool,
    /// What the server last noted about printing it (`job-printer-state-message`).
    pub message: Option<String>,
}

impl Job {
    /// The page sides the printer is done with and, when it can be told, how many it has to do,
    /// for a document of `file_pages` pages.
    pub fn sides(&self, file_pages: Option<u32>) -> (u32, Option<u32>) {
        let total = file_pages.filter(|_| !self.page_ranges).and_then(|pages| {
            let copies = self.copies.max(1);
            let mut each = pages.div_ceil(self.number_up.max(1));
            // Each copy on both sides starts on a new sheet.
            if self.two_sided && copies > 1 {
                each = each.next_multiple_of(2);
            }
            each.checked_mul(copies)
        });
        let done = match total {
            // Two sides of every sheet, and the last sheet has one page.
            Some(total) if self.two_sided && self.pages_done == total + 1 => total,
            _ => self.pages_done,
        };
        (done, total)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sides_count_copies_pages_to_a_side_and_both_sides() {
        let job = |copies, number_up, two_sided, pages_done| Job {
            copies,
            number_up,
            two_sided,
            pages_done,
            ..Default::default()
        };
        assert_eq!(job(1, 1, false, 2).sides(Some(4)), (2, Some(4)));
        assert_eq!(job(3, 1, false, 5).sides(Some(4)), (5, Some(12)));
        assert_eq!(job(1, 2, false, 1).sides(Some(5)), (1, Some(3)));
        // Three pages on both sides: the second sheet's back is blank.
        assert_eq!(job(1, 1, true, 4).sides(Some(3)), (3, Some(3)));
        assert_eq!(job(2, 1, true, 4).sides(Some(3)), (4, Some(8)));
        assert_eq!(job(1, 1, false, 4).sides(Some(3)), (4, Some(3)));
        assert_eq!(job(1, 1, false, 2).sides(None), (2, None));
        let some = Job {
            page_ranges: true,
            pages_done: 1,
            ..Default::default()
        };
        assert_eq!(some.sides(Some(9)), (1, None));
    }
}

//! Printer and job states in plain words. Callers decide how each looks; these only classify.

use crate::model::{Job, JobState, Printer, PrinterState};

/// Something a person has to deal with. Shown in amber.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trouble {
    PaperJam,
    OutOfPaper,
    OutOfInk,
    DoorOpen,
    OutputFull,
    Offline,
    FilterMissing,
    Other,
}

impl Trouble {
    pub fn text(self) -> &'static str {
        match self {
            Trouble::PaperJam => "Paper jam",
            Trouble::OutOfPaper => "Out of paper",
            Trouble::OutOfInk => "Out of ink",
            Trouble::DoorOpen => "Cover open",
            Trouble::OutputFull => "Output tray full",
            Trouble::Offline => "Not responding",
            Trouble::FilterMissing => "A part of the printer driver is missing",
            Trouble::Other => "Needs attention",
        }
    }
}

/// What one `printer-state-reasons` keyword means. The order of `Trouble` is the order of
/// urgency: of several, the first is shown.
fn trouble_of(reason: &str) -> Option<Trouble> {
    let (name, severity) = ["-error", "-warning", "-report"]
        .iter()
        .find_map(|s| reason.strip_suffix(s).map(|name| (name, *s)))
        .unwrap_or((reason, "-error"));
    // These stop printing whatever severity the driver gives them.
    let known = match name {
        "media-jam" => Some(Trouble::PaperJam),
        "media-empty" | "media-needed" => Some(Trouble::OutOfPaper),
        "toner-empty" | "marker-supply-empty" | "developer-empty" => Some(Trouble::OutOfInk),
        "cover-open" | "door-open" | "interlock-open" => Some(Trouble::DoorOpen),
        "output-area-full" => Some(Trouble::OutputFull),
        "offline" | "shutdown" | "timed-out" => Some(Trouble::Offline),
        "cups-missing-filter" | "cups-insecure-filter" => Some(Trouble::FilterMissing),
        // Not trouble: running low still prints, and the rest are progress notes.
        "paused"
        | "moving-to-paused"
        | "connecting-to-device"
        | "media-low"
        | "toner-low"
        | "marker-supply-low"
        | "developer-low"
        | "cups-waiting-for-job-completed" => return None,
        _ => None,
    };
    known.or((severity == "-error").then_some(Trouble::Other))
}

/// The most urgent trouble among the reasons.
pub fn trouble(reasons: &[String]) -> Option<Trouble> {
    reasons
        .iter()
        .filter_map(|r| trouble_of(r))
        .min_by_key(|t| *t as u8)
}

/// The most urgent trouble of a printer. One that the server could not reach or find, while
/// it has something to send, is not responding.
pub fn printer_trouble(printer: &Printer) -> Option<Trouble> {
    let lost = printer.unreachable && printer.state != PrinterState::Idle;
    trouble(&printer.reasons)
        .into_iter()
        .chain(lost.then_some(Trouble::Offline))
        .min_by_key(|t| *t as u8)
}

/// What tells `printer` from another of the same name: its location, else its queue name.
/// `None` when the name is enough.
pub fn told_apart<'a>(printers: &[Printer], printer: &'a Printer) -> Option<&'a str> {
    let same: Vec<&Printer> = printers
        .iter()
        .filter(|p| p.name != printer.name && p.title == printer.title)
        .collect();
    if same.is_empty() {
        return None;
    }
    let location = printer.location.as_deref();
    let location = location.filter(|_| same.iter().all(|p| p.location != printer.location));
    Some(location.unwrap_or(&printer.name))
}

/// What more the printer or the server says about its trouble: the message, or, for a trouble
/// that has no word of its own, the reason as the printer names it.
pub fn printer_says(printer: &Printer) -> Option<String> {
    let trouble = printer_trouble(printer)?;
    if printer.message.is_some() {
        return printer.message.clone();
    }
    if trouble != Trouble::Other {
        return None;
    }
    let reason = printer
        .reasons
        .iter()
        .find(|r| trouble_of(r) == Some(Trouble::Other))?;
    let name = ["-error", "-warning", "-report"]
        .iter()
        .find_map(|s| reason.strip_suffix(s))
        .unwrap_or(reason);
    let mut words = name.replace('-', " ");
    words.get_mut(..1)?.make_ascii_uppercase();
    Some(words)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrinterStatus {
    Ready,
    Printing,
    Paused,
    Trouble(Trouble),
}

impl PrinterStatus {
    pub fn of(printer: &Printer) -> PrinterStatus {
        if let Some(t) = printer_trouble(printer) {
            return PrinterStatus::Trouble(t);
        }
        match printer.state {
            PrinterState::Stopped => PrinterStatus::Paused,
            PrinterState::Printing => PrinterStatus::Printing,
            PrinterState::Idle => PrinterStatus::Ready,
        }
    }

    pub fn text(self) -> &'static str {
        match self {
            PrinterStatus::Ready => "Ready",
            PrinterStatus::Printing => "Printing",
            PrinterStatus::Paused => "Paused",
            PrinterStatus::Trouble(t) => t.text(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JobStatus {
    Waiting,
    Held,
    /// It was printing when the printer was paused, and begins again at page 1.
    StartsOver,
    Printing {
        pages_done: u32,
    },
    Trouble(Trouble),
    /// The printer lacks a program it needs, so no job sent to it comes out.
    CannotPrint,
    /// The server gave up on printing it and keeps it in the queue.
    Stopped,
    /// Taken off the printer by a deletion that can still be undone.
    Interrupted,
    /// Sent on to another printer.
    Moved,
    Finished,
    Deleted,
    Failed,
}

impl JobStatus {
    /// `printer` is the job's printer, when known.
    pub fn of(job: &Job, printer: Option<&Printer>) -> JobStatus {
        let cannot = printer.and_then(printer_trouble) == Some(Trouble::FilterMissing);
        match job.state {
            JobState::Pending | JobState::Processing if cannot => JobStatus::CannotPrint,
            JobState::Held => JobStatus::Held,
            JobState::Pending => {
                let paused = printer.is_some_and(|p| p.state == PrinterState::Stopped);
                if paused && job.pages_done > 0 {
                    JobStatus::StartsOver
                } else {
                    JobStatus::Waiting
                }
            }
            JobState::Processing => match printer.and_then(printer_trouble) {
                Some(t) => JobStatus::Trouble(t),
                None => JobStatus::Printing {
                    pages_done: job.pages_done,
                },
            },
            JobState::Stopped => JobStatus::Stopped,
            JobState::Completed => JobStatus::Finished,
            JobState::Canceled => JobStatus::Deleted,
            JobState::Aborted => JobStatus::Failed,
        }
    }

    /// `total` is the number of pages in the file, when it could be counted.
    /// Something a person has to deal with.
    pub fn is_trouble(self) -> bool {
        matches!(
            self,
            JobStatus::Trouble(_) | JobStatus::CannotPrint | JobStatus::Stopped | JobStatus::Failed
        )
    }

    pub fn text(self, total: Option<u32>) -> String {
        match self {
            JobStatus::Waiting => "Waiting".into(),
            JobStatus::Held => "Held".into(),
            JobStatus::StartsOver => "Starts over".into(),
            JobStatus::Printing { pages_done: 0 } => "Printing".into(),
            JobStatus::Printing { pages_done } => match total {
                Some(total) if total >= pages_done => format!("Page {pages_done} of {total}"),
                _ => format!("Page {pages_done}"),
            },
            JobStatus::Trouble(t) => t.text().into(),
            JobStatus::CannotPrint => "Cannot print".into(),
            JobStatus::Stopped | JobStatus::Failed => "Could not print".into(),
            JobStatus::Interrupted => "Stopped".into(),
            JobStatus::Moved => "Moved".into(),
            JobStatus::Finished => "Finished".into(),
            JobStatus::Deleted => "Deleted".into(),
        }
    }
}

/// The title of a row: the job's, or what stands in for one the server hides.
pub fn job_title(job: &Job) -> &str {
    job.title.as_deref().unwrap_or("Other job")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn printer(state: PrinterState, reasons: &[&str]) -> Printer {
        Printer {
            state,
            reasons: reasons.iter().map(|r| r.to_string()).collect(),
            ..Default::default()
        }
    }

    #[test]
    fn printer_words() {
        let words = |state, reasons: &[&str]| PrinterStatus::of(&printer(state, reasons)).text();
        use PrinterState::{Idle, Printing, Stopped};
        assert_eq!(words(Idle, &[]), "Ready");
        assert_eq!(
            words(
                Printing,
                &["marker-supply-low-warning", "toner-low-warning"]
            ),
            "Printing"
        );
        assert_eq!(words(Stopped, &["paused"]), "Paused");
        assert_eq!(words(Stopped, &["media-jam-error", "paused"]), "Paper jam");
        assert_eq!(words(Printing, &["media-empty-warning"]), "Out of paper");
        assert_eq!(words(Printing, &["offline-report"]), "Not responding");
    }

    #[test]
    fn printers_of_one_name_are_told_apart() {
        let laser = |name: &str, location: Option<&str>| Printer {
            name: name.into(),
            title: "Acme Laser".into(),
            location: location.map(Into::into),
            ..printer(PrinterState::Idle, &[])
        };
        let front = laser("laser", Some("Front desk"));
        let back = laser("laser-2", Some("Back room"));
        let bare = laser("laser-3", None);
        let all = [front.clone(), back.clone(), bare.clone()];
        assert_eq!(told_apart(&all, &front), Some("Front desk"));
        assert_eq!(told_apart(&all, &bare), Some("laser-3"));
        assert_eq!(told_apart(std::slice::from_ref(&front), &front), None);
    }

    #[test]
    fn job_words() {
        let job = |state, pages_done| Job {
            state,
            pages_done,
            ..Default::default()
        };
        let running = printer(PrinterState::Printing, &[]);
        let paused = printer(PrinterState::Stopped, &["paused"]);
        let empty = printer(PrinterState::Printing, &["media-empty-error"]);
        let words = |j: Job, p: &Printer, total| JobStatus::of(&j, Some(p)).text(total);
        use JobState::*;
        assert_eq!(words(job(Pending, 0), &running, None), "Waiting");
        let unfiltered = printer(PrinterState::Idle, &["cups-missing-filter-warning"]);
        assert_eq!(words(job(Pending, 0), &unfiltered, None), "Cannot print");
        assert_eq!(words(job(Pending, 3), &paused, None), "Starts over");
        assert_eq!(words(job(Processing, 0), &running, Some(12)), "Printing");
        assert_eq!(
            words(job(Processing, 5), &running, Some(12)),
            "Page 5 of 12"
        );
        // Copies make the printer's count pass the file's.
        assert_eq!(words(job(Processing, 13), &running, Some(12)), "Page 13");
        assert_eq!(words(job(Processing, 5), &empty, Some(12)), "Out of paper");
        assert_eq!(words(job(Stopped, 0), &running, None), "Could not print");
        assert_eq!(words(job(Completed, 2), &running, None), "Finished");
        assert_eq!(words(job(Aborted, 0), &running, None), "Could not print");
    }
}

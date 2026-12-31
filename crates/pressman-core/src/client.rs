//! What can be asked of the server.

use std::path::PathBuf;
use std::time::Duration;

use ipp::model::DelimiterTag;
use ipp::value::IppValue;

use crate::error::Error;
use crate::model::{Job, JobState, Printer, op};
use crate::order::{self, Entry};
use crate::parse;
use crate::transport::{MAX_BODY, Server};
use crate::wire::{self, Answer, Request, code};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Which {
    /// Jobs that have not left the queue: the printing one first, then in printing order.
    Queue,
    /// Finished, deleted and failed jobs, newest first.
    Finished,
}

/// How long CUPS may take to add a printer. It answers only when it has heard what the printer
/// is, which a sleeping one takes its time to say.
const ADD_LIMIT: Duration = Duration::from_secs(300);

/// Where the paper of a job comes from.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Ticket {
    /// An IPP media name.
    pub media: String,
    /// The PPD's words for the paper type and the tray, where they are to be set.
    pub paper_type: Option<String>,
    pub tray: Option<String>,
    /// Print in color, whatever the queue is set to.
    pub color: bool,
}

#[derive(Debug, Clone)]
pub struct Client {
    server: Server,
    user: String,
    /// `user` is the account this process runs as, which the server can verify on a socket.
    is_login: bool,
    /// The user's `lpoptions` file.
    options: Option<PathBuf>,
    /// The paper of the user's region.
    paper: Option<&'static str>,
    add_limit: Duration,
}

/// The name of the account this process runs as.
fn login() -> String {
    // SAFETY: getpwuid returns null or a pointer to a record that stays valid until the next
    // call; the name is copied out at once.
    unsafe {
        let record = libc::getpwuid(libc::geteuid());
        if !record.is_null() {
            return std::ffi::CStr::from_ptr((*record).pw_name)
                .to_string_lossy()
                .into_owned();
        }
    }
    std::env::var("USER").unwrap_or_else(|_| "anonymous".into())
}

pub(crate) fn printer_uri(printer: &str) -> String {
    let mut uri = String::from("ipp://localhost/printers/");
    for b in printer.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            uri.push(b as char);
        } else {
            uri.push_str(&format!("%{b:02X}"));
        }
    }
    uri
}

/// Puts a queue in printing order: what the printer is busy with, then by priority and number.
fn sort_queue(jobs: &mut [Job]) {
    let waiting = |j: &Job| matches!(j.state, JobState::Pending | JobState::Held);
    jobs.sort_by(|a, b| {
        waiting(a)
            .cmp(&waiting(b))
            .then_with(|| order::queue_order((a.priority, a.id), (b.priority, b.id)))
    });
}

impl Client {
    pub fn new(server: Server) -> Client {
        Client {
            server,
            user: login(),
            is_login: true,
            options: crate::options::path(),
            paper: crate::region::paper(),
            add_limit: ADD_LIMIT,
        }
    }

    pub fn from_env() -> Client {
        Client::new(Server::from_env())
    }

    /// The same, keeping the user's choices in `path` and not in `~/.cups/lpoptions`.
    pub fn with_user_options(mut self, path: PathBuf) -> Client {
        self.options = Some(path);
        self
    }

    /// The same, for a region that uses `paper`, or none that is known.
    pub fn with_region_paper(mut self, paper: Option<&'static str>) -> Client {
        self.paper = paper;
        self
    }

    /// The same, waiting `limit` for the server to add a printer.
    pub fn with_add_limit(mut self, limit: Duration) -> Client {
        self.add_limit = limit;
        self
    }

    pub(crate) fn add_limit(&self) -> Duration {
        self.add_limit
    }

    pub(crate) fn options_path(&self) -> Option<&std::path::Path> {
        self.options.as_deref()
    }

    pub(crate) fn region_paper(&self) -> Option<&'static str> {
        self.paper
    }

    /// A client that names another user in its requests, without proof. The server lets it do
    /// what anyone may do under that name.
    pub fn acting_as(server: Server, user: &str) -> Client {
        Client {
            server,
            user: user.into(),
            is_login: user == login(),
            options: crate::options::path(),
            paper: crate::region::paper(),
            add_limit: ADD_LIMIT,
        }
    }

    pub fn server(&self) -> &Server {
        &self.server
    }

    pub fn user(&self) -> &str {
        &self.user
    }

    pub(crate) fn send(&self, request: Request, path: &str) -> Result<Answer, Error> {
        self.send_with(request, path, &[])
    }

    pub(crate) fn send_with(
        &self,
        request: Request,
        path: &str,
        document: &[u8],
    ) -> Result<Answer, Error> {
        let peer = (self.is_login && self.server.is_socket()).then_some(self.user.as_str());
        request.send(&self.server, path, peer, document)
    }

    /// Sends a PDF to `printer` as an ordinary job.
    pub fn print_pdf(&self, printer: &str, title: &str, pdf: &[u8]) -> Result<(), Error> {
        self.print_job(printer, title, pdf, &[]).map(drop)
    }

    /// Sends a PDF whose page is the paper itself: one copy, on one side, at its own size, from
    /// the paper and feed that `ticket` names. Gives the job's number.
    pub fn print_exact(
        &self,
        printer: &str,
        title: &str,
        pdf: &[u8],
        ticket: &Ticket,
    ) -> Result<i32, Error> {
        let mut job = vec![
            ("media", wire::keyword(&ticket.media)?),
            ("print-scaling", wire::keyword("none")?),
            ("sides", wire::keyword("one-sided")?),
            ("copies", IppValue::Integer(1)),
            ("number-up", IppValue::Integer(1)),
        ];
        if ticket.color {
            job.push(("print-color-mode", wire::keyword("color")?));
        }
        // The words of the queue's PPD, which CUPS's filters and its IPP backend go by.
        if let Some(kind) = &ticket.paper_type {
            job.push(("MediaType", wire::name_value(kind)?));
        }
        if let Some(tray) = &ticket.tray {
            job.push(("InputSlot", wire::name_value(tray)?));
        }
        self.print_job(printer, title, pdf, &job)
    }

    fn print_job(
        &self,
        printer: &str,
        title: &str,
        pdf: &[u8],
        job: &[(&str, IppValue)],
    ) -> Result<i32, Error> {
        let mut request = Request::new(code::PRINT_JOB)?;
        request.attribute("printer-uri", wire::uri(&printer_uri(printer))?)?;
        request.user(&self.user)?;
        request.attribute("job-name", wire::name_value(title)?)?;
        request.attribute("document-format", wire::mime("application/pdf")?)?;
        for (name, value) in job {
            request.add(DelimiterTag::JobAttributes, name, value.clone())?;
        }
        let address = printer_uri(printer);
        let path = address.trim_start_matches("ipp://localhost");
        let answer = self.send_with(request, path, pdf)?;
        answer
            .groups(DelimiterTag::JobAttributes)
            .find_map(|g| parse::integer(g, "job-id"))
            .ok_or(Error::Protocol("no job in the answer"))
    }

    pub fn printers(&self) -> Result<Vec<Printer>, Error> {
        let mut request = Request::new(code::CUPS_GET_PRINTERS)?;
        request.user(&self.user)?;
        request.requested(parse::PRINTER_ATTRIBUTES)?;
        match self.send(request, "/") {
            Ok(answer) => Ok(answer
                .groups(DelimiterTag::PrinterAttributes)
                .filter_map(parse::printer)
                .collect()),
            // How CUPS says it has none.
            Err(Error::NotFound) => Ok(Vec::new()),
            Err(e) => Err(e),
        }
    }

    /// The printers that stay: without the ones CUPS made for a while.
    pub(crate) fn saved_printers(&self) -> Result<Vec<Printer>, Error> {
        let mut printers = self.printers()?;
        printers.retain(|p| !p.temporary);
        Ok(printers)
    }

    /// Whether a document is on `printer` now.
    pub(crate) fn printing(&self, printer: &str) -> Result<bool, Error> {
        let jobs = self.jobs(Which::Queue)?;
        Ok(jobs
            .iter()
            .any(|j| j.state == JobState::Processing && j.printer.eq_ignore_ascii_case(printer)))
    }

    /// The jobs of all printers.
    pub fn jobs(&self, which: Which) -> Result<Vec<Job>, Error> {
        self.read_jobs(which, None)
    }

    /// The first `count` of [`Which::Finished`], as the server cuts the list.
    pub fn newest_finished(&self, count: i32) -> Result<Vec<Job>, Error> {
        self.read_jobs(Which::Finished, Some(count))
    }

    fn read_jobs(&self, which: Which, count: Option<i32>) -> Result<Vec<Job>, Error> {
        let mut request = Request::new(code::GET_JOBS)?;
        request.attribute("printer-uri", wire::uri("ipp://localhost/")?)?;
        request.user(&self.user)?;
        request.requested(parse::JOB_ATTRIBUTES)?;
        let which_jobs = match which {
            Which::Queue => "not-completed",
            Which::Finished => "completed",
        };
        request.attribute("which-jobs", wire::keyword(which_jobs)?)?;
        if let Some(count) = count {
            request.attribute("limit", IppValue::Integer(count))?;
        }
        let answer = self.send(request, "/")?;
        let mut jobs: Vec<Job> = answer
            .groups(DelimiterTag::JobAttributes)
            .filter_map(|g| parse::job(g, &self.user))
            .collect();
        match which {
            Which::Queue => sort_queue(&mut jobs),
            Which::Finished => jobs.sort_by_key(|j| std::cmp::Reverse((j.completed, j.id))),
        }
        Ok(jobs)
    }

    fn job_request(&self, operation: u16, id: i32) -> Result<Request, Error> {
        let mut request = Request::new(operation)?;
        request.attribute("job-uri", wire::uri(&format!("ipp://localhost/jobs/{id}"))?)?;
        request.user(&self.user)?;
        Ok(request)
    }

    pub fn job(&self, id: i32) -> Result<Job, Error> {
        let mut request = self.job_request(code::GET_JOB_ATTRIBUTES, id)?;
        request.requested(parse::JOB_ATTRIBUTES)?;
        let answer = self.send(request, "/")?;
        answer
            .groups(DelimiterTag::JobAttributes)
            .find_map(|g| parse::job(g, &self.user))
            .ok_or(Error::Protocol("no job in the answer"))
    }

    /// The first file of a job, as it was sent. Only the job's owner and the server's
    /// administrators get it, and only while the server keeps it.
    pub fn document(&self, id: i32) -> Result<Vec<u8>, Error> {
        self.document_up_to(id, MAX_BODY)
    }

    /// [`Client::document`] with the answer, the file and a little around it, `max` bytes at most.
    pub fn document_up_to(&self, id: i32, max: u64) -> Result<Vec<u8>, Error> {
        let mut request = self.job_request(code::CUPS_GET_DOCUMENT, id)?;
        request.limit(max);
        request.attribute("document-number", IppValue::Integer(1))?;
        self.send(request, "/")?.into_data()
    }

    /// The first file of this user's job `id` that was made at `created`, `max` bytes at most.
    /// The job is read first: a server that started its numbers over could have another's
    /// job under this one.
    pub fn document_of(&self, id: i32, created: Option<i64>, max: u64) -> Result<Vec<u8>, Error> {
        let job = self.job(id)?;
        if !job.mine || job.created != created {
            return Err(Error::NotFound);
        }
        self.document_up_to(id, max)
    }

    fn job_operation(&self, operation: u16, id: i32) -> Result<(), Error> {
        let request = self.job_request(operation, id)?;
        self.send(request, "/jobs/").map(drop)
    }

    pub fn hold(&self, id: i32) -> Result<(), Error> {
        self.job_operation(op::HOLD_JOB, id)
    }

    pub fn release(&self, id: i32) -> Result<(), Error> {
        self.job_operation(op::RELEASE_JOB, id)
    }

    /// Takes the job off the queue for good. [`Client::delete`] is the kind that can be undone.
    pub fn cancel(&self, id: i32) -> Result<(), Error> {
        self.job_operation(op::CANCEL_JOB, id)
    }

    pub fn print_again(&self, id: i32) -> Result<(), Error> {
        self.job_operation(op::RESTART_JOB, id)
    }

    /// Sends a job that has not finished to another printer.
    pub fn move_to(&self, id: i32, printer: &str) -> Result<(), Error> {
        let mut request = self.job_request(op::MOVE_JOB, id)?;
        request.attribute("job-printer-uri", wire::uri(&printer_uri(printer))?)?;
        self.send(request, "/jobs/").map(drop)
    }

    pub fn set_priority(&self, id: i32, priority: i32) -> Result<(), Error> {
        let mut request = self.job_request(op::SET_JOB_ATTRIBUTES, id)?;
        request.add(
            DelimiterTag::JobAttributes,
            "job-priority",
            IppValue::Integer(priority),
        )?;
        self.send(request, "/jobs/").map(drop)
    }

    /// Moves a waiting or held job to position `to` among its printer's waiting and held jobs.
    /// When the move needs another user's job changed and the server refuses that, nothing
    /// is changed.
    pub fn move_job(&self, printer: &str, id: i32, to: usize) -> Result<(), Error> {
        let queue: Vec<Job> = self
            .jobs(Which::Queue)?
            .into_iter()
            .filter(|j| {
                j.printer == printer && matches!(j.state, JobState::Pending | JobState::Held)
            })
            .collect();
        let entries: Vec<Entry> = queue
            .iter()
            .map(|j| Entry {
                id: j.id,
                priority: j.priority,
            })
            .collect();
        let mut changes = order::plan_move(&entries, id, to).map_err(Error::Blocked)?;
        // Another user's job is the one the server may refuse, so it goes first.
        let mine = |id| queue.iter().any(|j| j.id == id && j.mine);
        changes.sort_by_key(|c| mine(c.id));
        for change in changes {
            self.set_priority(change.id, change.priority)?;
        }
        Ok(())
    }

    fn printer_operation(&self, operation: u16, printer: &str) -> Result<(), Error> {
        let mut request = Request::new(operation)?;
        request.attribute("printer-uri", wire::uri(&printer_uri(printer))?)?;
        request.user(&self.user)?;
        self.send(request, "/admin/").map(drop)
    }

    pub fn pause(&self, printer: &str) -> Result<(), Error> {
        self.printer_operation(op::PAUSE_PRINTER, printer)
    }

    pub fn resume(&self, printer: &str) -> Result<(), Error> {
        self.printer_operation(op::RESUME_PRINTER, printer)
    }
}

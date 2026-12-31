//! Reading from the printer itself.
//!
//! [`ask`] is the only code that connects to a printer, and it takes a [`Question`]: every
//! request it can make only reads.

use std::io::{self, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::{Duration, Instant};

use ipp::attribute::IppAttributeGroup;
use ipp::model::DelimiterTag;
use ipp::value::IppValue;

use crate::address::Target;
use crate::current::Current;
use crate::parse;
use crate::transport::exchange;
use crate::wire::{self, Answer, Request, code};

/// A printer's answers above this size are refused.
const MAX_ANSWER: u64 = 64 * 1024;
/// A printer's description lists more.
const MAX_ABOUT: u64 = 256 * 1024;

/// What is read about a printer to set it up.
const ABOUT: &[&str] = &[
    "printer-name",
    "printer-info",
    "printer-dns-sd-name",
    "printer-location",
    "printer-make-and-model",
    "printer-uuid",
    "printer-device-id",
    "printer-more-info",
    "printer-state",
    "color-supported",
    "sides-supported",
];

/// The job attributes that are read.
const JOB: &[&str] = &[
    "job-id",
    "job-name",
    "job-originating-user-name",
    "job-state",
    "job-impressions-completed",
    "job-media-sheets-completed",
    "sides",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Question {
    /// Whether the printer is in truth another print server.
    Kind,
    /// The jobs it has not finished.
    Jobs,
    Job(i32),
    /// What it is and can do.
    About,
    /// Its trouble and its paper right now.
    Current,
}

/// A printer as it describes itself. All of it is the printer's own words.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct About {
    pub info: Option<String>,
    pub dns_sd_name: Option<String>,
    pub location: Option<String>,
    pub model: Option<String>,
    pub uuid: Option<String>,
    pub device_id: Option<String>,
    pub more_info: Option<String>,
    pub color: Option<bool>,
    pub two_sided: Option<bool>,
}

/// A job as the printer describes it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Remote {
    pub id: i32,
    pub name: Option<String>,
    pub user: Option<String>,
    /// The IPP `job-state`: 3 pending to 9 completed.
    pub state: i32,
    pub impressions: Option<u32>,
    pub sheets: Option<u32>,
    pub two_sided: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Told {
    Kind { print_server: bool },
    Jobs(Vec<Remote>),
    About(Box<About>),
    Current(Current),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Failure {
    /// The printer wants a sign-in.
    SignIn,
    /// No such job.
    Gone,
    /// No answer, or not one that can be read.
    NoAnswer,
}

/// A connection that ends at a set time, however slowly the other side sends.
struct Timed {
    stream: TcpStream,
    until: Instant,
}

impl Timed {
    fn left(&self) -> io::Result<Duration> {
        let left = self.until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(io::ErrorKind::TimedOut.into());
        }
        Ok(left)
    }
}

impl Read for Timed {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.stream.set_read_timeout(Some(self.left()?))?;
        self.stream.read(buf)
    }
}

impl Write for Timed {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.stream.set_write_timeout(Some(self.left()?))?;
        self.stream.write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.stream.flush()
    }
}

fn connect(target: &Target, until: Instant) -> io::Result<Timed> {
    let mut failed = io::Error::from(io::ErrorKind::NotFound);
    for address in (target.host.as_str(), target.port).to_socket_addrs()? {
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(io::ErrorKind::TimedOut.into());
        }
        match TcpStream::connect_timeout(&address, left) {
            Ok(stream) => return Ok(Timed { stream, until }),
            Err(e) => failed = e,
        }
    }
    Err(failed)
}

fn post(
    target: &Target,
    tls: bool,
    body: &[u8],
    limit: Duration,
    max: u64,
) -> io::Result<(u16, Vec<u8>)> {
    let mut message = format!(
        "POST {} HTTP/1.1\r\nHost: {}\r\nContent-Type: application/ipp\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n",
        target.resource,
        target.authority(),
        body.len()
    )
    .into_bytes();
    message.extend_from_slice(body);
    let stream = connect(target, Instant::now() + limit)?;
    if !tls {
        return exchange(stream, &message, max);
    }
    // Printers sign their own certificates; CUPS's backend takes them as they come.
    let connector = native_tls::TlsConnector::builder()
        .danger_accept_invalid_certs(true)
        .danger_accept_invalid_hostnames(true)
        .build()
        .map_err(io::Error::other)?;
    let stream = connector
        .connect(&target.host, stream)
        .map_err(|_| io::Error::other("TLS"))?;
    exchange(stream, &message, max)
}

/// Whether anything takes connections there.
pub(crate) fn listens(target: &Target, limit: Duration) -> bool {
    connect(target, Instant::now() + limit).is_ok()
}

fn request(target: &Target, user: &str, question: Question) -> Option<Request> {
    let operation = match question {
        Question::Kind | Question::About | Question::Current => code::GET_PRINTER_ATTRIBUTES,
        Question::Jobs => code::GET_JOBS,
        Question::Job(_) => code::GET_JOB_ATTRIBUTES,
    };
    let mut request = Request::new(operation).ok()?;
    request
        .attribute("printer-uri", wire::uri(&target.uri()).ok()?)
        .ok()?;
    if let Question::Job(id) = question {
        request.attribute("job-id", IppValue::Integer(id)).ok()?;
    }
    request.user(user).ok()?;
    match question {
        Question::Kind => request.requested(&["cups-version"]).ok()?,
        Question::Jobs => {
            request.requested(JOB).ok()?;
            request
                .attribute("which-jobs", wire::keyword("not-completed").ok()?)
                .ok()?;
        }
        Question::Job(_) => request.requested(JOB).ok()?,
        Question::About => request.requested(ABOUT).ok()?,
        Question::Current => request
            .requested(&["printer-state", "printer-state-reasons", "media-ready"])
            .ok()?,
    }
    Some(request)
}

fn remote(group: &IppAttributeGroup) -> Option<Remote> {
    let count = |name| parse::integer(group, name).and_then(|n| u32::try_from(n).ok());
    Some(Remote {
        // An answer about one job need not repeat its number.
        id: parse::integer(group, "job-id").unwrap_or(0),
        name: parse::string(group, "job-name"),
        user: parse::string(group, "job-originating-user-name"),
        state: parse::integer(group, "job-state")?,
        impressions: count("job-impressions-completed"),
        sheets: count("job-media-sheets-completed"),
        two_sided: parse::two_sided(group),
    })
}

/// Asks the printer one question. `limit` covers the whole exchange. A plain connection the
/// printer turns away for wanting TLS is made again with it, and `target` remembers that.
pub(crate) fn ask(
    target: &mut Target,
    user: &str,
    question: Question,
    limit: Duration,
) -> Result<Told, Failure> {
    let body = request(target, user, question)
        .ok_or(Failure::NoAnswer)?
        .bytes();
    let max = if question == Question::About {
        MAX_ABOUT
    } else {
        MAX_ANSWER
    };
    let send = |target: &Target| {
        post(target, target.tls, &body, limit, max).map_err(|_| Failure::NoAnswer)
    };
    let (mut status, mut answer) = send(target)?;
    if status == 426 && !target.tls {
        target.tls = true;
        (status, answer) = send(target)?;
    }
    match status {
        200 => {}
        401 | 403 => return Err(Failure::SignIn),
        _ => return Err(Failure::NoAnswer),
    }
    let answer = Answer::read(answer).map_err(|e| match e {
        crate::Error::NotAllowed => Failure::SignIn,
        crate::Error::NotFound => Failure::Gone,
        _ => Failure::NoAnswer,
    })?;
    Ok(match question {
        Question::About => {
            let group = answer
                .groups(DelimiterTag::PrinterAttributes)
                .find(|g| g.get("printer-state").is_some())
                .ok_or(Failure::NoAnswer)?;
            let text = |name| parse::string(group, name).filter(|v| !v.trim().is_empty());
            Told::About(Box::new(About {
                info: text("printer-info"),
                dns_sd_name: text("printer-dns-sd-name"),
                location: text("printer-location"),
                model: text("printer-make-and-model"),
                uuid: text("printer-uuid"),
                device_id: text("printer-device-id"),
                more_info: text("printer-more-info"),
                color: parse::boolean(group, "color-supported"),
                two_sided: group.get("sides-supported").map(|_| {
                    parse::strings(group, "sides-supported")
                        .iter()
                        .any(|s| s.starts_with("two-sided"))
                }),
            }))
        }
        Question::Current => {
            let group = answer
                .groups(DelimiterTag::PrinterAttributes)
                .find(|g| g.get("printer-state-reasons").is_some())
                .ok_or(Failure::NoAnswer)?;
            Told::Current(Current {
                reasons: parse::strings(group, "printer-state-reasons"),
                loaded: parse::strings(group, "media-ready"),
            })
        }
        Question::Kind => Told::Kind {
            print_server: answer
                .groups(DelimiterTag::PrinterAttributes)
                .any(|g| g.get("cups-version").is_some()),
        },
        Question::Jobs | Question::Job(_) => Told::Jobs(
            answer
                .groups(DelimiterTag::JobAttributes)
                .filter_map(remote)
                .collect(),
        ),
    })
}

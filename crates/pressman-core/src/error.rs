use std::fmt;

/// Why a request did not do what was asked.
#[derive(Debug)]
pub enum Error {
    /// No server answered.
    Unreachable(std::io::Error),
    /// The server wants more rights than this user has.
    NotAllowed,
    /// The job or printer is in a state that does not permit this.
    NotPossible,
    /// A document is on the printer, and the change would have it printed again.
    Printing,
    /// The server is still adding the printer.
    StillAdding,
    /// No such job or printer.
    NotFound,
    /// The queue cannot be put in the wanted order.
    Blocked(crate::order::Blocked),
    /// The server answered with another failure, by IPP status code.
    Status(u16),
    /// The answer could not be understood.
    Protocol(&'static str),
    /// The note of a pending deletion could not be written.
    Journal(std::io::Error),
    /// The user's `lpoptions` file could not be read or written.
    Options(std::io::Error),
}

impl Error {
    /// What the log may hold of it: no text from the system or the server.
    pub fn for_log(&self) -> String {
        match self {
            Error::Unreachable(e) => format!("the print server did not answer ({})", e.kind()),
            Error::Journal(e) => format!("could not note the deletion ({})", e.kind()),
            Error::Options(e) => format!("the user's print options ({})", e.kind()),
            other => other.to_string(),
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Unreachable(e) => write!(f, "the print server did not answer: {e}"),
            Error::NotAllowed => f.write_str("not allowed"),
            Error::NotPossible => f.write_str("not possible now"),
            Error::Printing => f.write_str("a document is printing"),
            Error::StillAdding => f.write_str("the server is still adding the printer"),
            Error::NotFound => f.write_str("no longer there"),
            Error::Blocked(b) => write!(f, "the order cannot be changed: {b:?}"),
            Error::Status(s) => write!(f, "the print server refused with status {s:#06x}"),
            Error::Protocol(what) => write!(f, "unreadable answer: {what}"),
            Error::Journal(e) => write!(f, "could not note the deletion: {e}"),
            Error::Options(e) => write!(f, "the user's print options: {e}"),
        }
    }
}

impl std::error::Error for Error {}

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
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Unreachable(e) => write!(f, "the print server did not answer: {e}"),
            Error::NotAllowed => f.write_str("not allowed"),
            Error::NotPossible => f.write_str("not possible now"),
            Error::NotFound => f.write_str("no longer there"),
            Error::Blocked(b) => write!(f, "the order cannot be changed: {b:?}"),
            Error::Status(s) => write!(f, "the print server refused with status {s:#06x}"),
            Error::Protocol(what) => write!(f, "unreadable answer: {what}"),
            Error::Journal(e) => write!(f, "could not note the deletion: {e}"),
        }
    }
}

impl std::error::Error for Error {}

//! Log lines go to a callback the caller supplies, each with a level and a fixed name for its kind.
//! They hold counts, timings and error codes only. The levels are the ones of `eds-calendar`, which an app that only
//! reads address books does not carry.

use std::sync::Arc;

/// How much a line matters, as the system log has it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    /// Something the person asked for or counts on did not happen.
    Error,
    /// It went on, but not as it should.
    Warning,
    /// A rare fact that dates a story.
    Info,
    /// Only while looking for a fault.
    Debug,
}

/// Takes a line: its level, its kind and its text.
pub type LogSink = Arc<dyn Fn(Level, &'static str, &str) + Send + Sync>;

/// A sink that drops every line.
pub fn discard() -> LogSink {
    Arc::new(|_, _, _| {})
}

#[derive(Clone)]
pub(crate) struct Log(pub(crate) LogSink);

impl Log {
    #[cfg(feature = "write")]
    pub(crate) fn error(&self, kind: &'static str, msg: &str) {
        (self.0)(Level::Error, kind, msg);
    }

    pub(crate) fn warning(&self, kind: &'static str, msg: &str) {
        (self.0)(Level::Warning, kind, msg);
    }

    pub(crate) fn info(&self, kind: &'static str, msg: &str) {
        (self.0)(Level::Info, kind, msg);
    }

    pub(crate) fn debug(&self, kind: &'static str, msg: &str) {
        (self.0)(Level::Debug, kind, msg);
    }
}

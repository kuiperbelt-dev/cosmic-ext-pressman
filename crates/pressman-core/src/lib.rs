//! Printers and print jobs of a CUPS server. No GUI types.

#![cfg_attr(not(test), warn(clippy::print_stderr, clippy::print_stdout))]

mod address;
mod client;
mod controls;
mod count;
mod current;
mod delete;
mod discover;
pub mod envelope;
mod error;
mod found;
mod identity;
mod kind;
mod lookup;
mod messages;
mod model;
mod options;
mod order;
mod parse;
mod ppd;
mod printer;
mod quiet;
pub use cosmic_ext_devices::paper as region;
mod setup;
mod transport;
mod watch;
mod wire;
pub mod words;

pub use client::{Client, Ticket, Which};
pub use controls::{JobControls, PrinterControls, job_controls, printer_controls};
pub use current::loaded;
pub use delete::{Deletion, Journal, Recovered};
pub use discover::{Discovery, Progress, ServerSearch};
pub use error::Error;
pub use found::{Connection, Found};
pub use kind::{Ink, Kind, Machine, Marks};
pub use lookup::LookupError;
pub use model::{Job, JobState, Operations, Printer, PrinterState, Supply, op};
pub use order::{Blocked, Change, Entry, plan_move, queue_order};
pub use setup::{
    AddError, Choice, ColorMode, Finding, Offered, Quality, Setup, Sheet, Sides, Stored,
};
pub use transport::{MAX_BODY, Server};
pub use watch::{Bus, Snapshot, Timing, Update, Watcher};

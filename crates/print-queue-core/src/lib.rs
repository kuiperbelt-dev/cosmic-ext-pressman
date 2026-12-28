//! Printers and print jobs of a CUPS server. No GUI types.

#![cfg_attr(not(test), warn(clippy::print_stderr, clippy::print_stdout))]

mod address;
mod client;
mod controls;
mod count;
mod delete;
mod error;
mod kind;
mod messages;
mod model;
mod order;
mod parse;
mod printer;
mod quiet;
mod transport;
mod watch;
mod wire;
pub mod words;

pub use client::{Client, Which};
pub use controls::{JobControls, PrinterControls, job_controls, printer_controls};
pub use delete::{Deletion, Journal, Recovered};
pub use error::Error;
pub use kind::Kind;
pub use model::{Job, JobState, Operations, Printer, PrinterState, Supply, op};
pub use order::{Blocked, Change, Entry, plan_move, queue_order};
pub use transport::{MAX_BODY, Server};
pub use watch::{Bus, Snapshot, Timing, Update, Watcher};

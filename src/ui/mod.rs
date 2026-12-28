//! The window.

mod app;
mod by_key;
mod drawer;
mod layout;
pub(crate) mod rows;
pub(crate) mod style;
mod view;

pub(crate) use app::words_for;
pub use app::{App, Flags};

//! The window.

mod app;
pub mod by_key;
mod drawer;
mod layout;
pub(crate) mod rows;
mod setting;
mod setting_view;
pub(crate) mod style;
mod view;

pub(crate) use app::words_for;
pub use app::{App, Flags};

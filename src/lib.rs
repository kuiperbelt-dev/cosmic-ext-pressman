//! Print Queue for the COSMIC desktop: the jobs waiting on each printer, on CUPS.

#![cfg_attr(not(test), warn(clippy::print_stderr, clippy::print_stdout))]

#[macro_use]
mod say;
pub mod applet;
pub mod document;
pub mod fl;
pub mod format;
mod icons;
pub mod keys;
pub mod launch;
pub mod model;
pub mod notifier;
pub mod notify;
pub mod panel;
pub mod pictures;
pub mod popup;
pub mod preview;
pub mod settings;
pub mod ui;
pub mod viewer;
pub mod worker;

/// The name shown to people.
pub const APP_NAME: &str = "Print Queue";

/// The application id and the cosmic-config id. No hyphens: libcosmic turns the id into an object
/// path, which may not hold them.
pub const APP_ID: &str = "dev.kuiperbelt.PrintQueue";
/// The applet's own id; its desktop file carries the same name.
pub const APPLET_ID: &str = "dev.kuiperbelt.PrintQueue.Applet";
/// The applet's name in a panel set up before the ID changed. A hidden desktop file under it starts
/// the applet, which then puts [`APPLET_ID`] there.
pub const APPLET_ID_BEFORE: &str = "io.github.prestonbrown.cosmic_ext_print_queue_applet";

/// How long Undo is on offer.
pub const UNDO_FOR: std::time::Duration = std::time::Duration::from_secs(8);
/// The program that sets printers up, when the computer has it.
pub const PRINTER_SETTINGS: &str = "system-config-printer";

/// What "Print test page" sends, when the computer has it.
pub const TEST_PAGE: &str = "/usr/share/cups/data/default-testpage.pdf";

/// Whether a program of this name can be started.
pub fn on_path(program: &str) -> bool {
    std::env::var_os("PATH")
        .is_some_and(|path| std::env::split_paths(&path).any(|d| d.join(program).is_file()))
}

/// The time of day in UTC, to start a line of the log with.
pub fn clock() -> String {
    chrono::Utc::now()
        .format("%Y-%m-%dT%H:%M:%S%.3fZ")
        .to_string()
}

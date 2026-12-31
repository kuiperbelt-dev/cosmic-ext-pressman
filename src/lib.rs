//! Pressman, a print manager for the COSMIC desktop: printers, their jobs and envelopes, on CUPS.

#![cfg_attr(not(test), warn(clippy::print_stderr, clippy::print_stdout))]

pub mod applet;
pub mod carry;
pub mod document;
pub mod envelope;
pub mod fl;
pub mod following;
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
pub mod setup;
pub mod setup_worker;
pub mod small;
pub mod testpage;
pub mod ui;
pub mod viewer;
pub mod words;
pub mod worker;

/// The name shown to people.
pub const APP_NAME: &str = "Pressman";

/// The application id and the cosmic-config id. No hyphens: libcosmic turns the id into an object
/// path, which may not hold them.
pub const APP_ID: &str = "dev.kuiperbelt.Pressman";
/// The applet's own id; its desktop file carries the same name.
pub const APPLET_ID: &str = "dev.kuiperbelt.Pressman.Applet";
/// The applet's names in a panel set up under an earlier ID. A hidden desktop file under each
/// starts the applet, which then puts [`APPLET_ID`] there.
pub const APPLET_IDS_BEFORE: [&str; 2] = [
    "dev.kuiperbelt.PrintQueue.Applet",
    "io.github.prestonbrown.cosmic_ext_print_queue_applet",
];

/// How long Undo is on offer.
pub const UNDO_FOR: std::time::Duration = std::time::Duration::from_secs(8);

/// Whether a program of this name can be started.
pub fn on_path(program: &str) -> bool {
    std::env::var_os("PATH")
        .is_some_and(|path| std::env::split_paths(&path).any(|d| d.join(program).is_file()))
}

//! Starting the programs the window and the applet open.

use std::path::PathBuf;
use std::process::{Command, Stdio};

use crate::{PRINTER_SETTINGS, clock};

const WINDOW: &str = "cosmic-ext-print-queue";

/// A program installed beside this one when it is there, else the one on the PATH.
fn sibling(name: &str) -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join(name)))
        .filter(|p| p.exists())
        .unwrap_or_else(|| name.into())
}

/// `token` lets the program's window come forward.
fn spawn(mut command: Command, token: Option<&str>) {
    command.stdin(Stdio::null());
    if let Some(token) = token {
        command
            .env("XDG_ACTIVATION_TOKEN", token)
            .env("DESKTOP_STARTUP_ID", token);
    }
    match command.spawn() {
        Ok(mut child) => {
            std::thread::spawn(move || child.wait());
        }
        Err(e) => say!("{} a program could not be started: {}", clock(), e.kind()),
    }
}

/// The queue window, on `printer` if one is named. A window already open comes forward.
pub fn queue(printer: Option<&str>, token: Option<&str>) {
    let mut command = Command::new(sibling(WINDOW));
    if let Some(printer) = printer {
        command.args(["--printer", printer]);
    }
    spawn(command, token);
}

/// The desktop's page where applets are added to the panel.
pub fn panel_settings() {
    let (program, page) = crate::panel::SETTINGS;
    let mut command = Command::new(program);
    command.arg(page);
    spawn(command, None);
}

pub fn printer_settings(token: Option<&str>) {
    spawn(Command::new(PRINTER_SETTINGS), token);
}

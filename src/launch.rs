//! Starting the programs the window and the applet open.

use std::path::PathBuf;
use std::process::{Command, Stdio};

const WINDOW: &str = "cosmic-ext-pressman";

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
        Err(e) => cosmic_ext_log::error!(
            "launch-failed",
            "A program could not be started: {}",
            e.kind()
        ),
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

/// The "Print envelope" window, set to `printer` if one is named.
pub fn envelope(printer: Option<&str>, token: Option<&str>) {
    let mut command = Command::new(sibling(WINDOW));
    command.arg("--envelope");
    if let Some(printer) = printer {
        command.args(["--printer", printer]);
    }
    spawn(command, token);
}

/// Contacts' desktop file.
const CONTACTS: &str = "dev.kuiperbelt.Contacts.desktop";

/// The words that start Contacts, from its desktop file in the XDG data folders, or `None` when
/// it is not installed.
pub fn contacts_command() -> Option<Vec<String>> {
    let set = |name| std::env::var_os(name).filter(|v| !v.is_empty());
    let own = set("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| set("HOME").map(|home| PathBuf::from(home).join(".local/share")));
    let shared = set("XDG_DATA_DIRS").unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    let entry = own
        .into_iter()
        .chain(std::env::split_paths(&shared))
        .find_map(|dir| std::fs::read_to_string(dir.join("applications").join(CONTACTS)).ok())?;
    let exec = entry.lines().find_map(|line| line.strip_prefix("Exec="))?;
    let words: Vec<String> = exec
        .split_whitespace()
        .filter(|word| !word.starts_with('%'))
        .map(str::to_owned)
        .collect();
    (!words.is_empty()).then_some(words)
}

/// Contacts, started by the words of its desktop file.
pub fn contacts(words: &[String]) {
    let Some((program, args)) = words.split_first() else {
        return;
    };
    let mut command = Command::new(program);
    command.args(args);
    spawn(command, None);
}

/// The desktop's page where applets are added to the panel.
pub fn panel_settings() {
    let (program, page) = crate::panel::SETTINGS;
    let mut command = Command::new(program);
    command.arg(page);
    spawn(command, None);
}

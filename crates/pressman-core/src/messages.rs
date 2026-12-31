//! What `printer-state-message` says, as CUPS's own backends write it. They write it in the
//! job's language, so CUPS's translation catalogs are read for the other wordings.
//!
//! Only the words listed here are understood. Any other message says nothing about the printer.

use std::fs;
use std::path::Path;
use std::sync::OnceLock;

/// What a backend's message means for the connection to the printer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Says {
    /// The printer could not be reached or found.
    Unreachable,
    /// Being connected to, with no result yet.
    Connecting,
    /// A step of a connection that is there, or a printer that is busy with other work.
    Progress,
}

const WORDS: &[(Says, &str)] = &[
    (
        Says::Unreachable,
        "The printer may not exist or is unavailable at this time.",
    ),
    (
        Says::Unreachable,
        "The printer is unreachable at this time.",
    ),
    (Says::Unreachable, "The printer is not responding."),
    (Says::Unreachable, "The printer did not respond."),
    (Says::Unreachable, "Unable to locate printer."),
    (Says::Unreachable, "Unable to locate printer \"%s\"."),
    // What system-config-printer's udev helper writes on a USB queue it stops.
    (Says::Unreachable, "Unplugged or turned off"),
    // The USB backend, while the device is not there.
    (
        Says::Unreachable,
        "Waiting for printer to become available.",
    ),
    (Says::Connecting, "Connecting to printer."),
    (Says::Progress, "Connected to printer."),
    (Says::Progress, "Sending data to printer."),
    (Says::Progress, "Waiting for printer to finish."),
    (Says::Progress, "The printer is in use."),
    // What CUPS writes for a printer paused without a reason.
    (Says::Progress, "Paused"),
];

/// Where CUPS keeps its translations.
const CATALOGS: &str = "/usr/share/cups/locale";

/// A wording, as what comes before and after the name it holds, if it holds one.
type Wording = (Says, String, Option<String>);

fn wording(says: Says, text: &str) -> Wording {
    match text.split_once("%s") {
        Some((before, after)) => (says, before.into(), Some(after.into())),
        None => (says, text.into(), None),
    }
}

/// The text of a `msgid` or `msgstr` line.
fn quoted(line: &str) -> Option<String> {
    let inside = line.trim().strip_prefix('"')?.strip_suffix('"')?;
    Some(inside.replace("\\\"", "\"").replace("\\\\", "\\"))
}

/// The wordings of one catalog. CUPS writes each `msgid` and `msgstr` on one line.
fn translated(catalog: &str) -> Vec<Wording> {
    let mut found = Vec::new();
    let mut said = None;
    for line in catalog.lines() {
        if let Some(id) = line.strip_prefix("msgid ") {
            let id = quoted(id);
            said = WORDS
                .iter()
                .find(|(_, words)| Some(*words) == id.as_deref())
                .map(|&(says, _)| says);
        } else if let Some(text) = line.strip_prefix("msgstr ")
            && let Some(says) = said.take()
            && let Some(text) = quoted(text).filter(|t| !t.is_empty())
        {
            found.push(wording(says, &text));
        }
    }
    found
}

fn wordings(catalogs: &Path) -> Vec<Wording> {
    let mut all: Vec<Wording> = WORDS.iter().map(|&(s, w)| wording(s, w)).collect();
    for folder in fs::read_dir(catalogs).into_iter().flatten().flatten() {
        let language = folder.file_name();
        let file = folder
            .path()
            .join(format!("cups_{}.po", language.to_string_lossy()));
        if let Ok(catalog) = fs::read_to_string(file) {
            all.extend(translated(&catalog));
        }
    }
    all
}

fn matched(all: &[Wording], message: &str) -> Option<Says> {
    all.iter()
        .find(|(_, before, after)| match after {
            None => message == before,
            Some(after) => message
                .strip_prefix(before.as_str())
                .is_some_and(|rest| rest.ends_with(after.as_str())),
        })
        .map(|&(says, _, _)| says)
}

/// What `message` says, or `None` for words that are not known.
pub(crate) fn says(message: &str) -> Option<Says> {
    static ALL: OnceLock<Vec<Wording>> = OnceLock::new();
    matched(ALL.get_or_init(|| wordings(Path::new(CATALOGS))), message)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_translated_message_is_known_from_the_catalog() {
        let folder = tempfile::tempdir().unwrap();
        std::fs::create_dir(folder.path().join("de")).unwrap();
        std::fs::write(
            folder.path().join("de/cups_de.po"),
            "msgid \"The printer is unreachable at this time.\"\n\
             msgstr \"Der Drucker ist derzeit nicht erreichbar.\"\n\n\
             msgid \"Unable to locate printer \\\"%s\\\".\"\n\
             msgstr \"Der Drucker »%s« kann nicht lokalisiert werden.\"\n\n\
             msgid \"The printer is in use.\"\n\
             msgstr \"\"\n",
        )
        .unwrap();
        let all = wordings(folder.path());
        let of = |message| matched(&all, message);
        assert_eq!(
            of("Der Drucker ist derzeit nicht erreichbar."),
            Some(Says::Unreachable)
        );
        assert_eq!(
            of("Der Drucker »druck.example« kann nicht lokalisiert werden."),
            Some(Says::Unreachable)
        );
        assert_eq!(of("Der Drucker wartet."), None);
    }
}

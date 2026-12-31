//! Every key the window handles. The handler looks keys up here.

use cosmic::iced::core::keyboard::{Key, Modifiers, key::Named};
use cosmic::widget::menu::KeyBind;
use cosmic::widget::menu::key_bind::Modifier::{self, Alt, Ctrl, Shift};

use crate::fl;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Command {
    PrintNext,
    MoveUp,
    MoveDown,
    HoldRelease,
    Delete,
    Undo,
    SelectAll,
    Up,
    Down,
    ExtendUp,
    ExtendDown,
    First,
    Last,
    PageUp,
    PageDown,
    Menu,
    /// The job's document, in the previewer.
    Preview,
    /// The job's document, in the default program for its kind.
    Open,
    /// In the menu of a finished job; no key of its own.
    PrintAgain,
    Info,
    PauseResume,
    NextPrinter,
    ShowQueue,
    ShowFinished,
    ShowSetup,
    AddPrinter,
    /// Opens the envelope window; no key of its own.
    PrintEnvelope,
    /// Sends the selected jobs to the printer at this place in the list; no key of its own.
    MoveTo(usize),
    Settings,
    Shortcuts,
    About,
    Quit,
}

impl Command {
    pub fn words(self) -> String {
        match self {
            Command::PrintNext => fl!("print-next"),
            Command::MoveUp => fl!("move-up"),
            Command::MoveDown => fl!("move-down"),
            Command::HoldRelease => fl!("key-hold-release"),
            Command::Delete => fl!("delete"),
            Command::Undo => fl!("undo"),
            Command::SelectAll => fl!("menu-select-all"),
            Command::Up => fl!("key-up"),
            Command::Down => fl!("key-down"),
            Command::ExtendUp => fl!("key-extend-up"),
            Command::ExtendDown => fl!("key-extend-down"),
            Command::First => fl!("key-first"),
            Command::Last => fl!("key-last"),
            Command::PageUp => fl!("key-page-up"),
            Command::PageDown => fl!("key-page-down"),
            Command::Menu => fl!("key-menu"),
            Command::Preview => fl!("preview"),
            Command::Open => fl!("open"),
            Command::PrintAgain => fl!("print-again"),
            Command::Info => fl!("info"),
            Command::PauseResume => fl!("key-pause-resume"),
            Command::NextPrinter => fl!("key-next-printer"),
            Command::ShowQueue => fl!("queue"),
            Command::ShowFinished => fl!("history"),
            Command::ShowSetup => fl!("setup"),
            Command::AddPrinter => fl!("add-printer"),
            Command::PrintEnvelope => fl!("envelope-menu"),
            Command::MoveTo(_) => fl!("move-to"),
            Command::Settings => fl!("menu-settings"),
            Command::Shortcuts => fl!("menu-shortcuts"),
            Command::About => fl!("menu-about", name = crate::APP_NAME),
            Command::Quit => fl!("menu-quit"),
        }
    }
}

fn chord(modifiers: &[Modifier], key: Key) -> KeyBind {
    KeyBind {
        modifiers: modifiers.to_vec(),
        key,
    }
}

/// The other key that quits, as it closes a window elsewhere.
pub fn close_window() -> KeyBind {
    chord(&[Ctrl], Key::Character("w".into()))
}

/// In the order the shortcuts view lists them.
pub fn table() -> Vec<(Command, KeyBind)> {
    use Command::*;
    let ch = |c: &str| Key::Character(c.into());
    let named = Key::Named;
    vec![
        (PrintNext, chord(&[Ctrl, Shift], named(Named::ArrowUp))),
        (MoveUp, chord(&[Ctrl], named(Named::ArrowUp))),
        (MoveDown, chord(&[Ctrl], named(Named::ArrowDown))),
        (HoldRelease, chord(&[Ctrl], ch("h"))),
        (Delete, chord(&[], named(Named::Delete))),
        (Undo, chord(&[Ctrl], ch("z"))),
        (SelectAll, chord(&[Ctrl], ch("a"))),
        (Up, chord(&[], named(Named::ArrowUp))),
        (Down, chord(&[], named(Named::ArrowDown))),
        (ExtendUp, chord(&[Shift], named(Named::ArrowUp))),
        (ExtendDown, chord(&[Shift], named(Named::ArrowDown))),
        (First, chord(&[], named(Named::Home))),
        (Last, chord(&[], named(Named::End))),
        (PageUp, chord(&[], named(Named::PageUp))),
        (PageDown, chord(&[], named(Named::PageDown))),
        (Menu, chord(&[Shift], named(Named::F10))),
        (Menu, chord(&[], named(Named::ContextMenu))),
        (Preview, chord(&[], ch(" "))),
        (Open, chord(&[Ctrl], ch("o"))),
        (ShowQueue, chord(&[Ctrl], ch("1"))),
        (ShowFinished, chord(&[Ctrl], ch("2"))),
        (ShowSetup, chord(&[Ctrl], ch("3"))),
        (AddPrinter, chord(&[Ctrl], ch("n"))),
        (Info, chord(&[Ctrl], ch("i"))),
        (PauseResume, chord(&[Ctrl], ch("p"))),
        (NextPrinter, chord(&[Ctrl], named(Named::Tab))),
        (Settings, chord(&[Ctrl], ch(","))),
        (Shortcuts, chord(&[Ctrl], ch("?"))),
        (Quit, chord(&[Ctrl], ch("q"))),
        (Quit, close_window()),
    ]
}

/// A binding as the row menu and the shortcuts view write it: "Ctrl+↑", "Delete".
pub fn shown(bind: &KeyBind) -> String {
    cosmic_keylabel::text(bind)
}

/// The command of a key that went down. `repeat`: it is being held, and the system presses it
/// again. Delete takes one press for each job.
pub fn pressed(key: &Key, modifiers: Modifiers, repeat: bool) -> Option<Command> {
    command(key, modifiers).filter(|&c| !(repeat && c == Command::Delete))
}

pub fn command(key: &Key, modifiers: Modifiers) -> Option<Command> {
    // "?" is Shift and "/" on many keyboards, and Ctrl+/ means the same.
    if let Key::Character(c) = key
        && matches!(c.as_str(), "?" | "/")
        && modifiers.control()
        && !modifiers.alt()
        && !modifiers.logo()
    {
        return Some(Command::Shortcuts);
    }
    table()
        .into_iter()
        .find(|(_, bind)| {
            // Exact: Shift or Super held makes it another key.
            modifiers.control() == bind.modifiers.contains(&Ctrl)
                && modifiers.alt() == bind.modifiers.contains(&Alt)
                && modifiers.shift() == bind.modifiers.contains(&Shift)
                && !modifiers.logo()
                && match (&bind.key, key) {
                    (Key::Character(a), Key::Character(b)) => a.eq_ignore_ascii_case(b),
                    (a, b) => a == b,
                }
        })
        .map(|(command, _)| command)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_held_delete_key_deletes_once_and_a_held_arrow_keeps_moving() {
        let none = Modifiers::empty();
        let delete = Key::Named(Named::Delete);
        assert_eq!(pressed(&delete, none, false), Some(Command::Delete));
        assert_eq!(pressed(&delete, none, true), None);
        let down = Key::Named(Named::ArrowDown);
        assert_eq!(pressed(&down, none, true), Some(Command::Down));
    }
}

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
    /// Starts the program that adds and removes printers; no key of its own.
    PrinterSettings,
    Settings,
    Shortcuts,
    About,
    Close,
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
            Command::Menu => fl!("key-menu"),
            Command::Preview => fl!("preview"),
            Command::Open => fl!("open"),
            Command::PrintAgain => fl!("print-again"),
            Command::Info => fl!("info"),
            Command::PauseResume => fl!("key-pause-resume"),
            Command::NextPrinter => fl!("key-next-printer"),
            Command::PrinterSettings => fl!("menu-printer-settings"),
            Command::Settings => fl!("menu-settings"),
            Command::Shortcuts => fl!("menu-shortcuts"),
            Command::About => fl!("menu-about", name = crate::APP_NAME),
            Command::Close => fl!("menu-close"),
        }
    }
}

fn chord(modifiers: &[Modifier], key: Key) -> KeyBind {
    KeyBind {
        modifiers: modifiers.to_vec(),
        key,
    }
}

/// In the order the shortcuts view lists them.
pub fn table() -> Vec<(Command, KeyBind)> {
    use Command::*;
    let ch = |c: &str| Key::Character(c.into());
    let named = Key::Named;
    vec![
        (PrintNext, chord(&[Ctrl], named(Named::ArrowUp))),
        (MoveUp, chord(&[Alt], named(Named::ArrowUp))),
        (MoveDown, chord(&[Alt], named(Named::ArrowDown))),
        (HoldRelease, chord(&[Ctrl], ch("h"))),
        (Delete, chord(&[], named(Named::Delete))),
        (Undo, chord(&[Ctrl], ch("z"))),
        (SelectAll, chord(&[Ctrl], ch("a"))),
        (Up, chord(&[], named(Named::ArrowUp))),
        (Down, chord(&[], named(Named::ArrowDown))),
        (ExtendUp, chord(&[Shift], named(Named::ArrowUp))),
        (ExtendDown, chord(&[Shift], named(Named::ArrowDown))),
        (Menu, chord(&[Shift], named(Named::F10))),
        (Menu, chord(&[], named(Named::ContextMenu))),
        (Preview, chord(&[], ch(" "))),
        (Open, chord(&[Ctrl], ch("o"))),
        (Info, chord(&[Ctrl], ch("i"))),
        (PauseResume, chord(&[Ctrl], ch("p"))),
        (NextPrinter, chord(&[Ctrl], named(Named::Tab))),
        (Settings, chord(&[Ctrl], ch(","))),
        (Shortcuts, chord(&[Ctrl], ch("?"))),
        (Close, chord(&[Ctrl], ch("w"))),
    ]
}

/// A binding as the row menu and the shortcuts view write it: "Ctrl+↑", "Delete".
pub fn shown(bind: &KeyBind) -> String {
    cosmic_keylabel::text(bind)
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
    fn keys_need_exactly_their_modifiers() {
        let z = Key::Character("Z".into());
        assert_eq!(command(&z, Modifiers::CTRL), Some(Command::Undo));
        assert_eq!(command(&z, Modifiers::empty()), None);
        assert_eq!(command(&z, Modifiers::CTRL | Modifiers::SHIFT), None);
        assert_eq!(command(&z, Modifiers::CTRL | Modifiers::LOGO), None);
        assert_eq!(command(&z, Modifiers::CTRL | Modifiers::ALT), None);
        let up = Key::Named(Named::ArrowUp);
        assert_eq!(command(&up, Modifiers::empty()), Some(Command::Up));
        assert_eq!(command(&up, Modifiers::CTRL), Some(Command::PrintNext));
        assert_eq!(command(&up, Modifiers::ALT), Some(Command::MoveUp));
        assert_eq!(command(&up, Modifiers::SHIFT), Some(Command::ExtendUp));
    }

    #[test]
    fn the_shortcuts_key_is_a_question_mark_and_the_slash_still_works() {
        let shortcuts = Some(Command::Shortcuts);
        let shifted = Modifiers::CTRL | Modifiers::SHIFT;
        for (key, modifiers) in [("?", shifted), ("/", shifted), ("/", Modifiers::CTRL)] {
            assert_eq!(command(&Key::Character(key.into()), modifiers), shortcuts);
        }
        let question = Key::Character("?".into());
        assert_eq!(command(&question, Modifiers::SHIFT), None);
    }

    #[test]
    fn space_previews_and_ctrl_o_opens() {
        let preview = Some(Command::Preview);
        let space = Key::Character(" ".into());
        assert_eq!(command(&space, Modifiers::empty()), preview);
        assert_eq!(command(&space, Modifiers::CTRL), None);
        let o = Key::Character("o".into());
        assert_eq!(command(&o, Modifiers::CTRL), Some(Command::Open));
    }

    #[test]
    fn keys_are_written_as_printed() {
        let written = |command| {
            table()
                .iter()
                .find(|(c, _)| *c == command)
                .map(|(_, bind)| shown(bind))
                .unwrap()
        };
        assert_eq!(written(Command::PrintNext), "Ctrl+↑");
        assert_eq!(written(Command::MoveDown), "Alt+↓");
        assert_eq!(written(Command::HoldRelease), "Ctrl+H");
        assert_eq!(written(Command::Delete), "Delete");
        assert_eq!(written(Command::Preview), "Space");
        let menus: Vec<String> = table()
            .iter()
            .filter(|(c, _)| *c == Command::Menu)
            .map(|(_, bind)| shown(bind))
            .collect();
        assert_eq!(menus, ["Shift+F10", "MENU"]);
    }

    #[test]
    fn no_two_commands_share_a_key() {
        let table = table();
        for (n, (a, x)) in table.iter().enumerate() {
            for (b, y) in &table[n + 1..] {
                assert!(x != y, "{a:?} and {b:?}");
            }
        }
    }
}

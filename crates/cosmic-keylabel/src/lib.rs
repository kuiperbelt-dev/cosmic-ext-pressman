//! Readable key names for menus and for a keyboard shortcuts view, both made from the key map the app answers.

#![cfg_attr(not(test), warn(clippy::print_stderr, clippy::print_stdout))]

use std::collections::{BTreeMap, HashMap};

use cosmic::iced::keyboard::{Key, key::Named};
use cosmic::widget::menu::KeyBind;
use cosmic::widget::menu::key_bind::Modifier;

/// The key as people read it. libcosmic prints a named key with its Rust name and upper-cases a character key, so
/// the names here are spelled in capitals.
fn label(key: &Key) -> Key {
    // The space bar is matched as the character it types, which would print as nothing.
    if matches!(key, Key::Character(c) if c.as_str() == " ") {
        return Key::Character("SPACE".into());
    }
    let Key::Named(named) = key else {
        return key.clone();
    };
    let text = match named {
        Named::ArrowUp => "↑",
        Named::ArrowDown => "↓",
        Named::ArrowLeft => "←",
        Named::ArrowRight => "→",
        Named::PageUp => "PAGE UP",
        Named::PageDown => "PAGE DOWN",
        Named::Escape => "ESC",
        Named::PrintScreen => "PRINT SCREEN",
        Named::ContextMenu => "MENU",
        Named::MediaPlayPause => "PLAY/PAUSE",
        Named::AudioVolumeUp => "VOLUME UP",
        Named::AudioVolumeDown => "VOLUME DOWN",
        Named::AudioVolumeMute => "MUTE",
        _ => return key.clone(),
    };
    Key::Character(text.into())
}

fn relabeled(bind: &KeyBind) -> KeyBind {
    KeyBind {
        modifiers: bind.modifiers.clone(),
        key: label(&bind.key),
    }
}

/// The same bindings with keys relabeled for display. Never use it to match key presses.
pub fn for_menus<A: Clone>(binds: &HashMap<KeyBind, A>) -> HashMap<KeyBind, A> {
    binds
        .iter()
        .map(|(kb, a)| (relabeled(kb), a.clone()))
        .collect()
}

/// One binding as text, for example `Ctrl+Shift+↑`. The question mark is written `?` however it is typed.
pub fn text(bind: &KeyBind) -> String {
    let mut shown = relabeled(bind);
    let question = match &shown.key {
        Key::Character(c) if c.as_str() == "?" => true,
        Key::Character(c) if c.as_str() == "/" => shown.modifiers.contains(&Modifier::Shift),
        _ => false,
    };
    if question {
        shown.key = Key::Character("?".into());
        shown.modifiers.retain(|m| *m != Modifier::Shift);
    }
    // `KeyBind` prints a character key in capitals, and Esc is not written so.
    let shown = shown.to_string().replace(" + ", "+");
    shown.replace("ESC", "Esc").replace("SPACE", "Space")
}

/// The bindings that open the shortcuts view. Which of them a press matches depends on whether the toolkit reports
/// the shifted or the unshifted character.
pub fn help_binds() -> [KeyBind; 3] {
    let bind = |modifiers: &[Modifier], key: &str| KeyBind {
        modifiers: modifiers.to_vec(),
        key: Key::Character(key.into()),
    };
    [
        bind(&[Modifier::Ctrl], "?"),
        bind(&[Modifier::Ctrl, Modifier::Shift], "?"),
        bind(&[Modifier::Ctrl, Modifier::Shift], "/"),
    ]
}

/// One action of the shortcuts view and every key that does it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub label: String,
    pub keys: Vec<String>,
}

/// The rows under one heading.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Section<G> {
    pub group: G,
    pub rows: Vec<Row>,
}

/// The key map as grouped rows. `describe` names each action and its group; matching on the action there means a
/// new action cannot be left out. Groups come in the order of `G`, rows in the order of `A`, and the keys of a row
/// with fewer modifiers first.
pub fn sections<A: Clone + Ord, G: Clone + Ord>(
    binds: &HashMap<KeyBind, A>,
    describe: impl Fn(&A) -> (G, String),
) -> Vec<Section<G>> {
    let mut by_action: BTreeMap<&A, Vec<(usize, String)>> = BTreeMap::new();
    for (kb, a) in binds {
        let shown = text(kb);
        let mods = shown.matches('+').count();
        by_action.entry(a).or_default().push((mods, shown));
    }
    let mut groups: BTreeMap<G, Vec<Row>> = BTreeMap::new();
    for (a, mut keys) in by_action {
        keys.sort();
        keys.dedup();
        let (group, label) = describe(a);
        groups.entry(group).or_default().push(Row {
            label,
            keys: keys.into_iter().map(|(_, k)| k).collect(),
        });
    }
    groups
        .into_iter()
        .map(|(group, rows)| Section { group, rows })
        .collect()
}

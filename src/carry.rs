//! Takes over what the app kept while its package was cosmic-ext-print-queue: the settings, the
//! envelope window's memory, which notifications were sent and the deletions nobody is left to
//! finish. The old folders are only read, and nothing is copied over folders that are there.

use std::fs::{self, DirBuilder, File};
use std::io;
use std::os::unix::fs::DirBuilderExt;
use std::path::Path;

use cosmic_ext_parts::new_id::{Carried, Folder, carry, xdg};

/// The folder name of the earlier package, below `~/.config` and `~/.local/state`.
pub const FOLDER_BEFORE: &str = "cosmic-ext-print-queue";
const FOLDER: &str = "cosmic-ext-pressman";

/// Call first in `main` of every program of the app, before anything makes a folder.
pub fn run() {
    let config = xdg("XDG_CONFIG_HOME", ".config");
    let state = xdg("XDG_STATE_HOME", ".local/state");
    if let (Some(config), Some(state)) = (config, state) {
        between(&config, &state);
    }
}

fn between(config: &Path, state: &Path) {
    // The settings go last: an applet of the new version reads them once they are there.
    if let Err(e) = carry_state(state) {
        cosmic_ext_log::warning!(
            "carry-failed",
            "Earlier state was not taken over: {}",
            e.kind()
        );
    }
    let settings = Folder::within(config, FOLDER_BEFORE, FOLDER);
    if let Carried::Failed(e) = carry(&[settings]) {
        cosmic_ext_log::warning!(
            "carry-failed",
            "Earlier settings were not taken over: {}",
            e.kind()
        );
    }
}

/// The state folder also holds locks, and notes of deletions that a program still running owns.
/// Those stay where they are, so this copies by name instead of the whole folder.
fn carry_state(state: &Path) -> io::Result<()> {
    let (old, new) = (state.join(FOLDER_BEFORE), state.join(FOLDER));
    if !old.is_dir() || new.exists() {
        return Ok(());
    }
    let part = state.join(format!(".{FOLDER}.{}.part", std::process::id()));
    let copied = copy_state(&old, &part).and_then(|()| fs::rename(&part, &new));
    if copied.is_err() {
        let _ = fs::remove_dir_all(&part);
    }
    // Another program that started at the same time has done it.
    if new.is_dir() { Ok(()) } else { copied }
}

fn copy_state(old: &Path, new: &Path) -> io::Result<()> {
    let private = |path: &Path| DirBuilder::new().recursive(true).mode(0o700).create(path);
    private(&new.join("deleting"))?;
    let gone = |e: &io::Error| e.kind() == io::ErrorKind::NotFound;
    match fs::copy(old.join("notified.json"), new.join("notified.json")) {
        Err(e) if !gone(&e) => return Err(e),
        _ => {}
    }
    let notes = match fs::read_dir(old.join("deleting")) {
        Ok(notes) => notes,
        Err(e) if gone(&e) => return Ok(()),
        Err(e) => return Err(e),
    };
    for note in notes {
        let note = note?;
        let Ok(file) = File::open(note.path()) else {
            continue;
        };
        // Its owner holds it exclusively for as long as Undo is on offer. A copy would be
        // taken for a deletion left behind, and the job canceled at once.
        if file.try_lock_shared().is_ok() {
            fs::copy(note.path(), new.join("deleting").join(note.file_name()))?;
            let _ = file.unlock();
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_and_memory_are_carried_once_and_a_held_note_is_not() {
        let home = tempfile::tempdir().unwrap();
        let (config, state) = (home.path().join("config"), home.path().join("state"));
        let old_config = config.join("cosmic-ext-print-queue");
        let old_state = state.join("cosmic-ext-print-queue");
        fs::create_dir_all(&old_config).unwrap();
        fs::create_dir_all(old_state.join("deleting")).unwrap();
        fs::write(old_config.join("settings.json"), "settings").unwrap();
        fs::write(old_config.join("envelope.json"), "addresses").unwrap();
        fs::write(old_state.join("notified.json"), "said").unwrap();
        fs::write(old_state.join("notify.lock"), "").unwrap();
        fs::write(old_state.join("deleting/left"), "left").unwrap();
        fs::write(old_state.join("deleting/held"), "held").unwrap();
        let owner = File::open(old_state.join("deleting/held")).unwrap();
        owner.lock().unwrap();

        between(&config, &state);
        fs::write(old_config.join("envelope.json"), "changed since").unwrap();
        between(&config, &state);

        let new = |path: &str| fs::read_to_string(home.path().join(path)).ok();
        assert_eq!(
            [
                new("config/cosmic-ext-pressman/settings.json"),
                new("config/cosmic-ext-pressman/envelope.json"),
                new("state/cosmic-ext-pressman/notified.json"),
                new("state/cosmic-ext-pressman/deleting/left"),
                new("state/cosmic-ext-pressman/deleting/held"),
                new("state/cosmic-ext-pressman/notify.lock"),
            ],
            [
                Some("settings"),
                Some("addresses"),
                Some("said"),
                Some("left"),
                None,
                None
            ]
            .map(|s| s.map(String::from))
        );
        assert!(old_state.join("deleting/held").exists());
    }
}

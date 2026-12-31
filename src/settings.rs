//! The settings. The window writes them; the panel applet reads them.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

pub const NAME: &str = "settings.json";

/// When the panel shows the icon.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Icon {
    #[default]
    WhilePrinting,
    Always,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub icon: Icon,
    pub notify_finished: bool,
    /// A small window opens by itself while the person's jobs print.
    pub small_window: bool,
}

impl Default for Settings {
    fn default() -> Settings {
        Settings {
            icon: Icon::default(),
            notify_finished: true,
            small_window: true,
        }
    }
}

impl Settings {
    /// Under `XDG_CONFIG_HOME`, else `~/.config`.
    pub fn folder() -> Option<PathBuf> {
        let absolute = |v: &str| {
            std::env::var_os(v)
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
        };
        let config =
            absolute("XDG_CONFIG_HOME").or_else(|| absolute("HOME").map(|h| h.join(".config")))?;
        Some(config.join("cosmic-ext-pressman"))
    }

    /// The defaults when there is no file or it cannot be read.
    pub fn load(folder: &Path) -> Settings {
        fs::read(folder.join(NAME))
            .ok()
            .and_then(|text| serde_json::from_slice(&text).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, folder: &Path) -> io::Result<()> {
        fs::create_dir_all(folder)?;
        let part = folder.join(format!("{NAME}.part"));
        fs::write(&part, serde_json::to_vec_pretty(self)?)?;
        fs::rename(part, folder.join(NAME))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_read_back_and_default_when_absent() {
        let folder = tempfile::tempdir().unwrap();
        let fresh = Settings::load(folder.path());
        assert_eq!(fresh.icon, Icon::WhilePrinting);
        assert!(fresh.notify_finished);
        let changed = Settings {
            icon: Icon::Always,
            notify_finished: false,
            small_window: false,
        };
        changed.save(&folder.path().join("new")).unwrap();
        assert_eq!(Settings::load(&folder.path().join("new")), changed);
    }
}

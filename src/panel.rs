//! Whether the panel applet has been added to a panel or the dock, from what COSMIC's panel keeps in
//! its configuration. Notifications and the icon come from the applet, which the panel starts.

use std::io;

use cosmic::cosmic_config::{Config, ConfigGet};
use cosmic_ext_parts::new_id::{rename_applet, xdg};

use crate::{APPLET_ID, APPLET_IDS_BEFORE};

const PANEL: &str = "com.system76.CosmicPanel";

/// The program that has the panel's applet page, and the word that opens it there.
pub const SETTINGS: (&str, &str) = ("cosmic-settings", "panel-applet");

/// The applets of one panel: those at its two ends, and those in the middle.
type Applets = (Option<(Vec<String>, Vec<String>)>, Option<Vec<String>>);

fn among(panels: &[Applets]) -> bool {
    panels.iter().any(|(ends, middle)| {
        let ends = ends.iter().flat_map(|(a, b)| a.iter().chain(b));
        ends.chain(middle.iter().flatten())
            .any(|applet| applet == APPLET_ID || APPLET_IDS_BEFORE.contains(&applet.as_str()))
    })
}

/// Puts the applet's present name in the place of an earlier one, on panel and dock.
pub fn rename() -> io::Result<()> {
    let config = xdg("XDG_CONFIG_HOME", ".config").ok_or(io::ErrorKind::NotFound)?;
    for before in APPLET_IDS_BEFORE {
        rename_applet(&config, before, APPLET_ID)?;
    }
    Ok(())
}

/// `None` where there is no COSMIC panel to ask about.
pub fn has_applet() -> Option<bool> {
    let entries: Vec<String> = Config::new(PANEL, 1).ok()?.get("entries").ok()?;
    let panels: Vec<Applets> = entries
        .iter()
        .filter_map(|name| Config::new(&format!("{PANEL}.{name}"), 1).ok())
        .map(|panel| {
            (
                panel.get("plugins_wings").ok().flatten(),
                panel.get("plugins_center").ok().flatten(),
            )
        })
        .collect();
    Some(among(&panels))
}

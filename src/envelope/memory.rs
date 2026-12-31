//! What the envelope window keeps: the addresses, the sizes picked, and how each printer feeds.
//! One file in the app's config folder, readable by its owner alone.

use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use pressman_core::envelope::{End, Feed, Side, Slot};
use serde::{Deserialize, Serialize};

pub const NAME: &str = "envelope.json";

/// How many addresses that were printed are offered again.
pub const RECENT: usize = 5;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Memory {
    pub from: String,
    /// Off for envelopes with the sender already on them.
    pub from_on: bool,
    /// What stands in To.
    pub to: String,
    /// Addresses printed to, the latest first.
    pub recent: Vec<String>,
    /// By queue name, as are the four below. A queue's entry is the feed of the slot it used
    /// last, which is all that an earlier version reads.
    pub feeds: BTreeMap<String, SavedFeed>,
    /// What the test sheet showed for each slot of a queue.
    pub slot_feeds: BTreeMap<String, BTreeMap<SavedSlot, SavedFeed>>,
    /// Where the person said envelopes go in.
    pub slots: BTreeMap<String, SavedSlot>,
    /// The size last picked, as its IPP media name.
    pub sizes: BTreeMap<String, String>,
    pub printer: Option<String>,
}

impl Default for Memory {
    fn default() -> Memory {
        Memory {
            from: String::new(),
            from_on: true,
            to: String::new(),
            recent: Vec::new(),
            feeds: BTreeMap::new(),
            slot_feeds: BTreeMap::new(),
            slots: BTreeMap::new(),
            sizes: BTreeMap::new(),
            printer: None,
        }
    }
}

/// A [`Slot`] as the file names it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SavedSlot {
    Rear,
    Front,
    Tray,
}

impl From<Slot> for SavedSlot {
    fn from(slot: Slot) -> SavedSlot {
        match slot {
            Slot::Rear => SavedSlot::Rear,
            Slot::Front => SavedSlot::Front,
            Slot::Tray => SavedSlot::Tray,
        }
    }
}

impl From<SavedSlot> for Slot {
    fn from(saved: SavedSlot) -> Slot {
        match saved {
            SavedSlot::Rear => Slot::Rear,
            SavedSlot::Front => Slot::Front,
            SavedSlot::Tray => Slot::Tray,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedFeed {
    pub back: bool,
    pub stamp_at_top: bool,
}

impl From<Feed> for SavedFeed {
    fn from(feed: Feed) -> SavedFeed {
        SavedFeed {
            back: feed.side == Side::Back,
            stamp_at_top: feed.stamp == End::Top,
        }
    }
}

impl From<SavedFeed> for Feed {
    fn from(saved: SavedFeed) -> Feed {
        Feed {
            side: if saved.back { Side::Back } else { Side::Facing },
            stamp: if saved.stamp_at_top {
                End::Top
            } else {
                End::Bottom
            },
        }
    }
}

impl Memory {
    /// The defaults when there is no file. A file that cannot be read is put aside, so that the
    /// next save does not write over it.
    pub fn load(folder: &Path) -> Memory {
        let path = folder.join(NAME);
        let Ok(text) = fs::read(&path) else {
            return Memory::default();
        };
        serde_json::from_slice(&text).unwrap_or_else(|_| {
            let aside: PathBuf = folder.join(format!("{NAME}.unreadable"));
            let _ = fs::rename(&path, aside);
            Memory::default()
        })
    }

    pub fn save(&self, folder: &Path) -> io::Result<()> {
        fs::create_dir_all(folder)?;
        let part = folder.join(format!("{NAME}.part"));
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&part)?;
        file.write_all(&serde_json::to_vec_pretty(self)?)?;
        fs::rename(part, folder.join(NAME))
    }

    /// Makes `slot` the one `queue` uses. A feed saved for the queue alone becomes that
    /// slot's. Returns whether anything changed.
    pub fn use_slot(&mut self, queue: &str, slot: Slot) -> bool {
        let before = (
            self.feeds.get(queue).copied(),
            self.slot_feeds.get(queue).cloned(),
        );
        if let (None, Some(&feed)) = (&before.1, before.0.as_ref()) {
            let of_queue = self.slot_feeds.entry(queue.to_owned()).or_default();
            of_queue.insert(slot.into(), feed);
        }
        match self.slot_feed(queue, slot) {
            Some(feed) => self.feeds.insert(queue.to_owned(), feed.into()),
            None => self.feeds.remove(queue),
        };
        before
            != (
                self.feeds.get(queue).copied(),
                self.slot_feeds.get(queue).cloned(),
            )
    }

    pub fn slot_feed(&self, queue: &str, slot: Slot) -> Option<Feed> {
        let feed = self.slot_feeds.get(queue)?.get(&slot.into())?;
        Some((*feed).into())
    }

    pub fn learned(&mut self, queue: &str, slot: Slot, feed: Feed) {
        let of_queue = self.slot_feeds.entry(queue.to_owned()).or_default();
        of_queue.insert(slot.into(), feed.into());
        self.feeds.insert(queue.to_owned(), feed.into());
    }

    /// Puts `address` first among the recent ones.
    pub fn printed_to(&mut self, address: &str) {
        let address = address.trim();
        if address.is_empty() {
            return;
        }
        self.recent.retain(|a| a != address);
        self.recent.insert(0, address.to_owned());
        self.recent.truncate(RECENT);
    }

    /// The recent addresses to offer for what is typed: all while nothing is, else those with a
    /// word in the name that starts with it. None once a second line is there.
    pub fn suggestions(&self, typed: &str) -> Vec<&str> {
        if typed.trim_end_matches('\n').contains('\n') {
            return Vec::new();
        }
        let typed = typed.trim().to_lowercase();
        self.recent
            .iter()
            .map(String::as_str)
            .filter(|a| {
                let name = a.lines().next().unwrap_or_default().to_lowercase();
                typed.is_empty()
                    || (name != typed
                        && (name.starts_with(&typed)
                            || name.split_whitespace().any(|w| w.starts_with(&typed))))
            })
            .take(3)
            .collect()
    }
}

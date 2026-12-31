//! What the processes of Pressman tell each other: whether a window of it has the keyboard, and
//! whether the popup of a panel icon is open. Each holds a shared lock on a file in the runtime
//! folder for as long as that is so, and an applet finds it taken. A lock goes with its process,
//! however that ends.

use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::Write;
use std::path::PathBuf;

/// Held by a window with the keyboard.
pub const WINDOW: &str = "window.lock";
/// Held by an applet with its popup open. It is written to at each change, for those who watch it.
pub const POPUP: &str = "popup.lock";

pub fn folder() -> Option<PathBuf> {
    let runtime = std::env::var_os("XDG_RUNTIME_DIR")?;
    Some(PathBuf::from(runtime).join("cosmic-ext-pressman"))
}

fn open(name: &str) -> std::io::Result<File> {
    let folder = folder().ok_or(std::io::ErrorKind::NotFound)?;
    fs::create_dir_all(&folder)?;
    OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(folder.join(name))
}

/// A hold on one of the locks.
#[derive(Debug)]
pub struct Following {
    name: &'static str,
    held: Option<File>,
    /// Set while the lock cannot be taken, so that it is logged once.
    failed: bool,
}

impl Following {
    pub fn new(name: &'static str) -> Following {
        Following {
            name,
            held: None,
            failed: false,
        }
    }

    /// Takes the lock, or lets it go.
    pub fn hold(&mut self, hold: bool) {
        if hold == self.held.is_some() {
            return;
        }
        self.held = None;
        // Waits only for another's look, which is over at once.
        let file = open(self.name).and_then(|mut file| {
            if hold {
                file.lock_shared()?;
            }
            file.write_all(b" ")?;
            Ok(file)
        });
        match file {
            Ok(file) => {
                self.held = hold.then_some(file);
                if std::mem::take(&mut self.failed) {
                    cosmic_ext_log::info!("lock-back", "The lock {} is held again", self.name);
                }
            }
            Err(e) => {
                if !std::mem::replace(&mut self.failed, true) {
                    cosmic_ext_log::warning!(
                        "lock-failed",
                        "The lock {} cannot be held: {}",
                        self.name,
                        e.kind()
                    );
                }
            }
        }
    }
}

/// Whether some process holds the lock.
pub fn in_use(name: &str) -> bool {
    open(name).is_ok_and(|file| match file.try_lock() {
        Ok(()) => {
            let _ = file.unlock();
            false
        }
        Err(e) => matches!(e, TryLockError::WouldBlock),
    })
}

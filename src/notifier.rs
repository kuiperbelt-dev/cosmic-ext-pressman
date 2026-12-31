//! Sends the applet's notifications over D-Bus, on a thread of its own, and opens the queue
//! when one is clicked.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};
use std::thread;

use futures_util::StreamExt;
use pressman_core::{Client, Snapshot, Which};
use zbus::Variant;

use crate::notify::{Note, Teller};
use crate::settings::Settings;
use crate::{APP_ID, APP_NAME, fl, launch};

const NAME: &str = "org.freedesktop.Notifications";
const PATH: &str = "/org/freedesktop/Notifications";

/// The notifications that can still be clicked, with their printers, and the activation token
/// each was given.
type Clickable = Arc<Mutex<HashMap<u32, (String, Option<String>)>>>;

/// The body may be read as markup.
fn plain(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// Its summary, body and buttons. "default" is the click on the notification itself.
fn parts(note: &Note) -> (String, String, Vec<String>, &str) {
    let (printer, title, summary) = match note {
        Note::Trouble {
            printer,
            title,
            trouble,
        } => (printer, title, crate::words::trouble(*trouble)),
        Note::Finished { printer, title } => (printer, title, fl!("note-finished")),
        Note::Failed {
            printer,
            title,
            job,
        } => (printer, title, fl!("note-failed", title = job.as_str())),
    };
    let actions = ["default", "open"]
        .into_iter()
        .flat_map(|key| [key.to_string(), fl!("open-queue")])
        .collect();
    (summary, plain(title), actions, printer)
}

async fn send(connection: &zbus::Connection, note: &Note, shown: &Clickable) -> zbus::Result<()> {
    let (summary, body, actions, printer) = parts(note);
    let hints = HashMap::from([("desktop-entry", Variant::from(APP_ID))]);
    let reply = connection
        .call_method(
            Some(NAME),
            PATH,
            Some(NAME),
            "Notify",
            &(APP_NAME, 0u32, APP_ID, summary, body, actions, hints, -1i32),
        )
        .await?;
    let id: u32 = reply.body().deserialize()?;
    if let Ok(mut shown) = shown.lock() {
        shown.insert(id, (printer.to_string(), None));
    }
    Ok(())
}

/// Follows the clicks. Signals of other programs' notifications are not in `shown`.
async fn listen(connection: zbus::Connection, shown: Clickable) -> zbus::Result<()> {
    let rule = zbus::MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .interface(NAME)
        .build()?;
    let mut signals = zbus::MessageStream::for_match_rule(rule, &connection, None).await?;
    while let Some(Ok(signal)) = signals.next().await {
        let member = signal.header().member().map(|m| m.to_string());
        let body = signal.body();
        let Ok(mut shown) = shown.lock() else {
            break;
        };
        match member.as_deref() {
            Some("ActivationToken") => {
                if let Ok((id, token)) = body.deserialize::<(u32, String)>()
                    && let Some(entry) = shown.get_mut(&id)
                {
                    entry.1 = Some(token);
                }
            }
            Some("ActionInvoked") => {
                if let Ok((id, _action)) = body.deserialize::<(u32, String)>()
                    && let Some((printer, token)) = shown.remove(&id)
                {
                    launch::queue(Some(&printer), token.as_deref());
                }
            }
            Some("NotificationClosed") => {
                if let Ok((id, _reason)) = body.deserialize::<(u32, u32)>() {
                    shown.remove(&id);
                }
            }
            _ => {}
        }
    }
    Ok(())
}

fn seconds_since_1970() -> i64 {
    chrono::Utc::now().timestamp()
}

/// What the small window shows already, and so is not told as well.
#[derive(Clone, Debug, Default)]
pub struct Shown {
    /// The end of the last job.
    pub finished: bool,
    /// The printers whose trouble is on screen.
    pub troubles: Vec<String>,
}

impl Shown {
    fn has(&self, note: &Note) -> bool {
        match note {
            Note::Finished { .. } => self.finished,
            Note::Trouble { printer, .. } => self.troubles.contains(printer),
            Note::Failed { .. } => false,
        }
    }
}

/// Takes each reading of the server, and says what is due.
#[derive(Clone)]
pub struct Notifier(Sender<(Snapshot, Shown)>);

impl Notifier {
    /// `state` is the folder of the lock and of what has been said, `settings` that of the
    /// settings file. `speaks` is told after each look whether this applet is the one that shows
    /// and tells.
    pub fn start(
        client: Client,
        state: PathBuf,
        settings: PathBuf,
        speaks: impl Fn(bool) + Send + 'static,
    ) -> Notifier {
        let (give, readings) = mpsc::channel::<(Snapshot, Shown)>();
        thread::spawn(move || {
            let connection = zruntime::block_on(zbus::Connection::session())
                .inspect_err(|_| {
                    cosmic_ext_log::warning!(
                        "no-notifications",
                        "No notifications: the session bus did not connect"
                    )
                })
                .ok();
            let clickable = Clickable::default();
            if let Some(connection) = &connection {
                let (listening, clicks) = (connection.clone(), clickable.clone());
                thread::spawn(move || {
                    if zruntime::block_on(listen(listening, clicks)).is_err() {
                        cosmic_ext_log::warning!(
                            "clicks-failed",
                            "Clicks on notifications are not followed"
                        );
                    }
                });
            }
            let mut teller = Teller::new(state);
            while let Ok((snapshot, shown)) = readings.recv() {
                let notes = teller.look(&snapshot, seconds_since_1970(), || {
                    client.jobs(Which::Finished).ok()
                });
                speaks(teller.speaking());
                let Some(connection) = &connection else {
                    continue;
                };
                for note in notes {
                    let wanted = !shown.has(&note)
                        && (!matches!(note, Note::Finished { .. })
                            || Settings::load(&settings).notify_finished);
                    if wanted && zruntime::block_on(send(connection, &note, &clickable)).is_err() {
                        cosmic_ext_log::warning!("notify-failed", "A notification was not sent");
                    }
                }
            }
        });
        Notifier(give)
    }

    pub fn look(&self, snapshot: &Snapshot, shown: Shown) {
        // Fails only when the thread is gone.
        let _ = self.0.send((snapshot.clone(), shown));
    }
}

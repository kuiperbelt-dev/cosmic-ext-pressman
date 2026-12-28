//! Sends the applet's notifications over D-Bus, on a thread of its own, and opens the queue
//! when one is clicked.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};
use std::thread;

use futures_util::StreamExt;
use print_queue_core::words::Trouble;
use print_queue_core::{Client, Snapshot, Which};
use zbus::Variant;

use crate::notify::{Note, Teller};
use crate::settings::Settings;
use crate::{APP_ID, APP_NAME, PRINTER_SETTINGS, clock, fl, launch, on_path};

const NAME: &str = "org.freedesktop.Notifications";
const PATH: &str = "/org/freedesktop/Notifications";

/// The notifications that can still be clicked, with their printers, and the activation token
/// each was given.
type Shown = Arc<Mutex<HashMap<u32, (String, Option<String>)>>>;

/// The body may be read as markup.
fn plain(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// Its summary, body and buttons. "default" is the click on the notification itself.
fn parts(note: &Note) -> (String, String, Vec<String>, &str) {
    let (printer, title, summary, settings) = match note {
        Note::Trouble {
            printer,
            title,
            trouble,
        } => (
            printer,
            title,
            trouble.text().to_string(),
            *trouble == Trouble::FilterMissing && on_path(PRINTER_SETTINGS),
        ),
        Note::Finished { printer, title } => (printer, title, fl!("note-finished"), false),
        Note::Failed {
            printer,
            title,
            job,
        } => (
            printer,
            title,
            fl!("note-failed", title = job.as_str()),
            false,
        ),
    };
    let button = if settings {
        ["settings".to_string(), fl!("add-remove-printers")]
    } else {
        ["open".to_string(), fl!("open-queue")]
    };
    let mut actions = vec!["default".to_string(), fl!("open-queue")];
    actions.extend(button);
    (summary, plain(title), actions, printer)
}

async fn send(connection: &zbus::Connection, note: &Note, shown: &Shown) -> zbus::Result<()> {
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
async fn listen(connection: zbus::Connection, shown: Shown) -> zbus::Result<()> {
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
                if let Ok((id, action)) = body.deserialize::<(u32, String)>()
                    && let Some((printer, token)) = shown.remove(&id)
                {
                    if action == "settings" {
                        launch::printer_settings(token.as_deref());
                    } else {
                        launch::queue(Some(&printer), token.as_deref());
                    }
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

/// Takes each reading of the server, and says what is due.
#[derive(Clone)]
pub struct Notifier(Sender<Snapshot>);

impl Notifier {
    /// `state` is the folder of the lock and of what has been said, `settings` that of the
    /// settings file.
    pub fn start(client: Client, state: PathBuf, settings: PathBuf) -> Notifier {
        let (give, readings) = mpsc::channel::<Snapshot>();
        thread::spawn(move || {
            let connection = match zruntime::block_on(zbus::Connection::session()) {
                Ok(connection) => connection,
                Err(e) => {
                    say!("{} no notifications: {e}", clock());
                    return;
                }
            };
            let shown = Shown::default();
            let (listening, clicks) = (connection.clone(), shown.clone());
            thread::spawn(move || {
                if let Err(e) = zruntime::block_on(listen(listening, clicks)) {
                    say!("{} clicks on notifications are not followed: {e}", clock());
                }
            });
            let mut teller = Teller::new(state);
            while let Ok(snapshot) = readings.recv() {
                let notes = teller.look(&snapshot, seconds_since_1970(), || {
                    client.jobs(Which::Finished).ok()
                });
                for note in notes {
                    let wanted = !matches!(note, Note::Finished { .. })
                        || Settings::load(&settings).notify_finished;
                    if wanted && let Err(e) = zruntime::block_on(send(&connection, &note, &shown)) {
                        say!("{} a notification was not sent: {e}", clock());
                    }
                }
            }
        });
        Notifier(give)
    }

    pub fn look(&self, snapshot: &Snapshot) {
        // Fails only without a session bus, which has been said.
        let _ = self.0.send(snapshot.clone());
    }
}

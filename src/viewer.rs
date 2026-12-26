//! Fetching a job's document off the UI thread and handing the copy to the previewer or to the
//! default program for its kind.

use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, SystemTime};

use cosmic::app::Task;
use cosmic::iced::futures::StreamExt;
use cosmic::iced::futures::channel::mpsc;
use print_queue_core::{Client, Error, Job};

use crate::document::{self, Kind, Refusal, Store, Use};
use crate::preview::Key;
use crate::{clock, on_path};

const PREVIEWER: &str = "cosmic-ext-previewer";
const OPENER: &str = "xdg-open";
const BUS_NAME: &str = "io.github.prestonbrown.cosmic-ext-previewer";
const OBJECT: &str = "/io/github/prestonbrown/cosmic_ext_previewer";
const INTERFACE: &str = "io.github.prestonbrown.cosmic_ext_previewer1";
/// How long the previewer has to answer, including the bus starting it.
const CALL_TIMEOUT: Duration = Duration::from_secs(10);
/// A document that takes longer than this is said to be on its way.
const SLOW: Duration = Duration::from_millis(700);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    /// The document is still being fetched.
    Slow(Key),
    /// The copy is with the program that shows it.
    Done(Key),
    /// What was being fetched is no longer wanted.
    Canceled(Key),
    Failed(Key, Refusal),
}

#[derive(Default)]
struct State {
    /// Counts requests: only the latest one is carried out.
    wanted: u64,
    fetching: Option<(Key, Use)>,
    /// The copy the previewer was last given.
    shown: Option<(Key, PathBuf)>,
}

struct Inner {
    client: Client,
    store: Option<Store>,
    previewer: bool,
    opener: bool,
    state: Mutex<State>,
    bus: Mutex<Option<zbus::Connection>>,
    reply: Box<dyn Fn(Event) + Send + Sync>,
}

#[derive(Clone)]
pub struct Viewer(Arc<Inner>);

/// A `file://` address with every byte that may not stand as it is escaped.
fn file_uri(path: &Path) -> String {
    let mut uri = String::from("file://");
    for &b in path.as_os_str().as_bytes() {
        if b.is_ascii_alphanumeric() || b"-._~/".contains(&b) {
            uri.push(b as char);
        } else {
            uri.push_str(&format!("%{b:02X}"));
        }
    }
    uri
}

fn refusal(error: &Error) -> Refusal {
    match error {
        Error::NotAllowed => Refusal::NotAllowed,
        Error::NotFound | Error::NotPossible => Refusal::Gone,
        // The transport refuses an answer over the limit before reading it.
        Error::Unreachable(e) if e.to_string() == "answer too large" => Refusal::TooLarge,
        _ => Refusal::Server,
    }
}

/// Whether a failed call means nobody is there to show the file. An error from a previewer
/// that did answer is not, and neither is silence: the bus still delivers the call to one that
/// is slow to start.
fn absent(error: &zbus::Error) -> bool {
    match error {
        zbus::Error::MethodError(name, ..) => {
            matches!(
                name.as_str(),
                "org.freedesktop.DBus.Error.ServiceUnknown"
                    | "org.freedesktop.DBus.Error.NameHasNoOwner"
            ) || name
                .as_str()
                .starts_with("org.freedesktop.DBus.Error.Spawn.")
        }
        _ => false,
    }
}

impl Inner {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn drop_shown(&self) {
        let shown = self.state().shown.take();
        if let (Some(store), Some((_, path))) = (&self.store, shown) {
            store.remove(&path);
        }
    }
}

impl Viewer {
    /// Also gives the task that brings what happened. Removes copies left by earlier runs.
    pub fn start<M: Send + 'static>(
        client: Client,
        message: impl Fn(Event) -> M + Send + 'static,
    ) -> (Viewer, Task<M>) {
        let (send, receive) = mpsc::unbounded();
        let store = std::env::var_os("XDG_RUNTIME_DIR")
            .filter(|v| !v.is_empty())
            .map(|v| Store::new(Path::new(&v)));
        if let Some(store) = &store {
            store.sweep(SystemTime::now(), |pid| {
                Path::new("/proc").join(pid.to_string()).exists()
            });
        }
        let viewer = Viewer(Arc::new(Inner {
            client,
            store,
            previewer: on_path(PREVIEWER),
            opener: on_path(OPENER),
            state: Mutex::default(),
            bus: Mutex::default(),
            reply: Box::new(move |event| {
                let _ = send.unbounded_send(event);
            }),
        }));
        let task = Task::run(receive.map(message), cosmic::Action::App);
        (viewer, task)
    }

    /// Whether Preview is offered for this job.
    pub fn can_preview(&self, job: &Job, finished: bool) -> bool {
        (self.0.previewer || self.0.opener) && self.holds(job, finished)
    }

    /// Whether Open is offered for this job.
    pub fn can_open(&self, job: &Job, finished: bool) -> bool {
        self.0.opener && self.holds(job, finished)
    }

    fn holds(&self, job: &Job, finished: bool) -> bool {
        self.0.store.is_some() && document::offered(job, finished)
    }

    /// Shows the job's document in the previewer; asked again, closes it. Without the previewer
    /// this is [`Viewer::open`].
    pub fn preview(&self, job: &Job) {
        if !self.0.previewer {
            self.open(job);
            return;
        }
        let key = (job.id, job.created);
        let shown = {
            let state = self.0.state();
            state
                .shown
                .as_ref()
                .filter(|s| s.0 == key)
                .map(|s| s.1.clone())
        };
        match shown {
            // The same address again is how the previewer is told to close.
            Some(path) => {
                let inner = self.0.clone();
                thread::spawn(move || show(&inner, key, &path));
            }
            None => self.fetch(job, Use::Preview),
        }
    }

    pub fn open(&self, job: &Job) {
        self.fetch(job, Use::Open);
    }

    /// Fetches the document; asked for the same again before it has come, takes it back.
    fn fetch(&self, job: &Job, what: Use) {
        let key = (job.id, job.created);
        let number = {
            let mut state = self.0.state();
            state.wanted += 1;
            if state.fetching == Some((key, what)) {
                state.fetching = None;
                drop(state);
                (self.0.reply)(Event::Canceled(key));
                return;
            }
            state.fetching = Some((key, what));
            state.wanted
        };
        let inner = self.0.clone();
        thread::spawn(move || {
            thread::sleep(SLOW);
            let state = inner.state();
            if state.wanted == number && state.fetching.is_some() {
                (inner.reply)(Event::Slow(key));
            }
        });
        let inner = self.0.clone();
        let job = job.clone();
        thread::spawn(move || {
            let copy = copy(&inner, &job, what);
            {
                let mut state = inner.state();
                if state.wanted != number {
                    drop(state);
                    if let (Some(store), Ok((path, true))) = (&inner.store, copy) {
                        store.remove(&path);
                    }
                    return;
                }
                state.fetching = None;
            }
            match (copy, what) {
                (Ok((path, _)), Use::Preview) => show(&inner, key, &path),
                (Ok((path, fresh)), Use::Open) => open(&inner, key, &path, fresh),
                (Err(why), _) => {
                    say!("{} job {} is not shown: {why:?}", clock(), key.0);
                    (inner.reply)(Event::Failed(key, why));
                }
            }
        });
    }

    /// Closes the preview of ours and removes its copy. Opened copies stay.
    pub fn quit(&self) {
        let shown = self.0.state().shown.is_some();
        let bus = self.0.bus.lock().ok().and_then(|b| b.clone());
        if shown
            && let Some(bus) = bus
            && let Err(e) = tell_to_close(&bus)
        {
            say!("{} the preview was not closed: {e}", clock());
        }
        if let Some(store) = &self.0.store {
            store.end();
        }
    }
}

/// Sends Close and asks for no answer: a previewer that hangs must not hold up quitting.
fn tell_to_close(bus: &zbus::Connection) -> zbus::Result<()> {
    let close = zbus::message::Message::method_call(OBJECT, "Close")
        .destination(BUS_NAME)
        .interface(INTERFACE)
        .with_flags(zbus::message::Flags::NO_REPLY_EXPECTED)
        .build(&())?;
    zruntime::block_on(bus.send(&close))
}

/// A copy of the job's document, and whether it was made now. To open, the copy made before
/// does.
fn copy(inner: &Inner, job: &Job, what: Use) -> Result<(PathBuf, bool), Refusal> {
    document::check(job)?;
    let store = inner.store.as_ref().ok_or(Refusal::NoCopy)?;
    let server = inner.client.server().to_string();
    let mark = document::mark(&server, (job.id, job.created));
    if what == Use::Open
        && let Some(path) = store.opened(&mark)
    {
        return Ok((path, false));
    }
    let bytes = inner
        .client
        .document_of(job.id, job.created, document::LIMIT)
        .map_err(|e| refusal(&e))?;
    let kind = Kind::of(&bytes).ok_or(Refusal::Kind)?;
    let name = document::file_name(job.title.as_deref().unwrap_or_default(), kind);
    let path = store
        .write(what, &mark, &name, &bytes)
        .map_err(|e| match e.kind() {
            std::io::ErrorKind::StorageFull => Refusal::NoRoom,
            _ => Refusal::NoCopy,
        })?;
    Ok((path, true))
}

/// Hands the copy to the default program. A new copy no program takes goes at once.
fn open(inner: &Inner, key: Key, path: &Path, fresh: bool) {
    let child = Command::new(OPENER)
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    let Ok(mut child) = child else {
        return failed_open(inner, key, path, fresh);
    };
    (inner.reply)(Event::Done(key));
    // The opener may stay for as long as the program it started.
    if !child.wait().is_ok_and(|s| s.success()) {
        failed_open(inner, key, path, fresh);
    }
}

fn failed_open(inner: &Inner, key: Key, path: &Path, fresh: bool) {
    if fresh && let Some(store) = &inner.store {
        store.remove(path);
    }
    say!("{} job {} was not opened", clock(), key.0);
    (inner.reply)(Event::Failed(key, Refusal::NoProgram));
}

/// The session bus, connected once, with the previewer's `Closed` listened for.
fn bus(inner: &Arc<Inner>) -> zbus::Result<zbus::Connection> {
    let mut bus = inner.bus.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(bus) = &*bus {
        return Ok(bus.clone());
    }
    let (connection, mut closed) = zruntime::block_on(async {
        let connection = zbus::connection::Builder::session()
            .method_timeout(CALL_TIMEOUT)
            .build()
            .await?;
        let rule = zbus::MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .path(OBJECT)
            .interface(INTERFACE)
            .member("Closed")
            .build()?;
        let closed = zbus::MessageStream::for_match_rule(rule, &connection, None).await?;
        zbus::Result::Ok((connection, closed))
    })?;
    let listening = inner.clone();
    thread::spawn(move || {
        while zruntime::block_on(closed.next()).is_some() {
            listening.drop_shown();
        }
    });
    *bus = Some(connection.clone());
    Ok(connection)
}

/// Gives the previewer the copy. The one it had before goes.
fn show(inner: &Arc<Inner>, key: Key, path: &Path) {
    let before = {
        let mut state = inner.state();
        state.shown.replace((key, path.to_owned()))
    };
    if let (Some(store), Some((_, old))) = (&inner.store, before)
        && old != path
    {
        store.remove(&old);
    }
    let asked = bus(inner).and_then(|bus| {
        zruntime::block_on(bus.call_method(
            Some(BUS_NAME),
            OBJECT,
            Some(INTERFACE),
            "ShowFile",
            &(file_uri(path), ""),
        ))
    });
    match asked {
        Ok(_) => (inner.reply)(Event::Done(key)),
        // Installed, and not started by the bus: started here, it says nothing when it closes.
        Err(e) if absent(&e) => {
            say!("{} the previewer is not on the bus: {e}", clock());
            match Command::new(PREVIEWER)
                .arg(path)
                .stdin(Stdio::null())
                .spawn()
            {
                Ok(mut child) => {
                    inner.state().shown = None;
                    (inner.reply)(Event::Done(key));
                    let _ = child.wait();
                    if let Some(store) = &inner.store {
                        store.remove(path);
                    }
                }
                Err(_) => {
                    inner.drop_shown();
                    (inner.reply)(Event::Failed(key, Refusal::NoProgram));
                }
            }
        }
        Err(e) => {
            say!("{} the previewer did not show job {}: {e}", clock(), key.0);
            inner.drop_shown();
            (inner.reply)(Event::Failed(key, Refusal::NoProgram));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A bus of this test's own, with no services to start. Ends when dropped.
    struct PrivateBus {
        daemon: std::process::Child,
        address: String,
        _folder: tempfile::TempDir,
    }

    impl PrivateBus {
        fn start() -> PrivateBus {
            let folder = tempfile::tempdir().unwrap();
            let config = folder.path().join("bus.conf");
            std::fs::write(
                &config,
                format!(
                    "<busconfig><type>session</type><listen>unix:dir={}</listen>\
                     <auth>EXTERNAL</auth><policy context=\"default\"><allow user=\"*\"/>\
                     <allow own=\"*\"/><allow send_destination=\"*\" eavesdrop=\"true\"/>\
                     <allow eavesdrop=\"true\"/></policy></busconfig>",
                    folder.path().display()
                ),
            )
            .unwrap();
            let mut daemon = Command::new("dbus-daemon")
                .arg(format!("--config-file={}", config.display()))
                .args(["--nofork", "--print-address=1"])
                .stdout(Stdio::piped())
                .spawn()
                .unwrap();
            let mut address = String::new();
            std::io::BufRead::read_line(
                &mut std::io::BufReader::new(daemon.stdout.take().unwrap()),
                &mut address,
            )
            .unwrap();
            PrivateBus {
                daemon,
                address: address.trim().into(),
                _folder: folder,
            }
        }

        fn connect(&self) -> zbus::Connection {
            zruntime::block_on(async {
                zbus::connection::Builder::address(self.address.as_str())
                    .method_timeout(CALL_TIMEOUT)
                    .build()
                    .await
            })
            .unwrap()
        }
    }

    impl Drop for PrivateBus {
        fn drop(&mut self) {
            let _ = self.daemon.kill();
            let _ = self.daemon.wait();
        }
    }

    #[test]
    fn quitting_tells_a_previewer_that_hangs_to_close_without_waiting() {
        let bus = PrivateBus::start();
        // Holds the previewer's name and answers nothing.
        let hung = bus.connect();
        let mut heard = zbus::MessageStream::from(&hung);
        zruntime::block_on(hung.request_name(BUS_NAME)).unwrap();
        let viewer = Viewer(Arc::new(Inner {
            client: Client::new(print_queue_core::Server::Socket("/nonexistent".into())),
            store: None,
            previewer: true,
            opener: false,
            state: Mutex::new(State {
                shown: Some(((1, None), "/nonexistent/a.pdf".into())),
                ..State::default()
            }),
            bus: Mutex::new(Some(bus.connect())),
            reply: Box::new(|_| ()),
        }));
        let start = std::time::Instant::now();
        viewer.quit();
        assert!(
            start.elapsed() < Duration::from_secs(1),
            "{:?}",
            start.elapsed()
        );
        let (send, told) = std::sync::mpsc::channel();
        thread::spawn(move || {
            while let Some(Ok(message)) = zruntime::block_on(heard.next()) {
                if message
                    .header()
                    .member()
                    .is_some_and(|m| m.as_str() == "Close")
                {
                    let _ = send.send(());
                }
            }
        });
        told.recv_timeout(Duration::from_secs(5)).expect("Close");
    }

    #[test]
    fn an_address_escapes_what_would_end_or_change_it() {
        assert_eq!(
            file_uri(Path::new("/run/a b/#1?.pdf")),
            "file:///run/a%20b/%231%3F.pdf"
        );
        assert_eq!(file_uri(Path::new("/é%.pdf")), "file:///%C3%A9%25.pdf");
    }
}

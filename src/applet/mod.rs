//! The panel applet: an icon while there are jobs, and a popup with each printer's queue.
//!
//! It works the print server through the same model and worker as the window.

mod view;
mod window;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use std::time::Instant;

use cosmic::app::{Core, Task};
use cosmic::applet::token::subscription::{
    TokenRequest, TokenUpdate, activation_token_subscription,
};
use cosmic::cctk::sctk::output::OutputInfo;
use cosmic::cctk::sctk::reexports::calloop;
use cosmic::cctk::wayland_client::Proxy;
use cosmic::iced::core::keyboard::{Key, key::Named};
use cosmic::iced::core::window as surface;
use cosmic::iced::event::{self, Event, PlatformSpecific, wayland};
use cosmic::iced::futures::StreamExt;
use cosmic::iced::futures::channel::mpsc;
use cosmic::iced::{Rectangle, Subscription, keyboard, mouse};
use cosmic::surface::action::destroy_popup;
use cosmic::{Element, widget};
use notify::{RecursiveMode, Watcher as _};
use pressman_core::{Bus, Client, Job, JobState, Journal, Snapshot, Update};

use crate::following::Following;
use crate::model::Model;
use crate::notifier::{Notifier, Shown};
use crate::pictures::Pictures;
use crate::popup::{Popup, second_press};
use crate::preview::{Key as FileKey, Preview};
use crate::settings::{self, Settings};
use crate::small::{self, Small};
use crate::ui::words_for;
use crate::viewer::{self, Viewer};
use crate::worker::{Act, Reply, Worker};
use crate::{APPLET_ID, UNDO_FOR, fl, following, launch};

/// Runs the applet in the panel.
pub fn run() -> cosmic::iced::Result {
    fl::init();
    if let Err(e) = crate::panel::rename() {
        cosmic_ext_log::warning!(
            "panel-rename-failed",
            "The applet's name in the panel was not changed: {}",
            e.kind()
        );
    }
    let client = Client::from_env();
    cosmic_ext_log::debug!(
        "server",
        "applet: the print server is {}",
        client.server().reach()
    );
    let (Some(journal), Some(settings)) = (Journal::for_user(), Settings::folder()) else {
        cosmic_ext_log::error!("no-home", "No home folder for the app's own files");
        std::process::exit(1);
    };
    let flags = Flags {
        client,
        journal,
        bus: Bus::System,
        settings,
    };
    cosmic::applet::run::<Applet>(flags)
}

/// How long a failure is said.
const SAY_FOR: Duration = Duration::from_secs(5);
/// How long it is said that a document is on its way, at most.
const GETTING_FOR: Duration = Duration::from_secs(120);
/// How often an applet that does not show the small window looks whether it now does.
const TAKE_OVER_EVERY: Duration = Duration::from_secs(3);

pub struct Flags {
    client: Client,
    journal: Journal,
    bus: Bus,
    /// The folder of the settings file.
    settings: PathBuf,
}

#[derive(Clone, Debug)]
pub enum Message {
    /// Replies are not `Clone`, which messages have to be: each is taken out once.
    Reply(Arc<Mutex<Option<Reply>>>),
    Previewed(FileKey, Arc<Preview>),
    /// The picture of a job was pressed.
    Peek(i32),
    Viewer(viewer::Event),
    /// The time of the note of this number is up.
    NoteExpired(u64),
    /// The time of the refusal of this number is up.
    SaidExpired(u64),
    Surface(cosmic::surface::Action<Message>),
    /// The panel icon was pressed, at this place.
    Open(Rectangle),
    PopupClosed(surface::Id),
    /// A screen was added or changed, with its height, or removed.
    Screen(u32, Option<i32>),
    /// The pointer came onto the popup or left it.
    Over(bool),
    /// The pointer has left a window.
    Left(surface::Id),
    Hold(i32),
    Release(i32),
    PrintAgain(i32),
    Delete(i32),
    Undo(i32),
    /// The offer of the deletion of this number is over.
    Expired(u64),
    Pause(String),
    Resume(String),
    OpenQueue,
    Token(TokenUpdate),
    SettingsChanged,
    Escape,
    /// Whether this applet is the one that shows the small window and sends notifications.
    Speaks(bool),
    /// The popup of some panel icon opened or closed.
    Popups,
    /// The compositor closed a surface.
    Gone(surface::Id),
    /// A job has waited long enough for the small window.
    SmallDue,
    /// The time of the ending of this number is up.
    SmallDone(u64),
    /// The pointer came onto the small window or left it.
    SmallOver(bool),
    SmallClose,
    SmallOpenQueue,
    TakeOver,
}

pub struct Applet {
    core: Core,
    popup_id: Option<surface::Id>,
    over: bool,
    /// The height of each screen, by its id.
    screens: HashMap<u32, i32>,
    pub popup: Popup,
    pub model: Model,
    pub settings: Settings,
    settings_folder: PathBuf,
    pub pictures: Pictures,
    viewer: Viewer,
    /// What is said under a job's title about looking at its document.
    note: Option<(i32, String)>,
    notes: u64,
    /// The job deleted last, and when.
    deleted_at: Option<(i32, Instant)>,
    worker: Worker,
    /// Counts deletions, so that the timer of an earlier one does not end a later one.
    deletions: u64,
    /// The only sender of notifications: the window has none.
    notifier: Option<Notifier>,
    pub small: Small,
    /// The surface of the small window, while it is there.
    small_id: Option<surface::Id>,
    small_over: bool,
    /// Tells the applets of the other panels that the popup is open here.
    popup_open: Following,
    speaks: bool,
    /// A wake for a job that is due is on its way.
    waking: bool,
    /// The ending a timer has been started for, and whether its time is up.
    ending: (u64, bool),
    /// The last reading, for an applet that has yet to take over.
    reading: Option<Snapshot>,
    /// Set while the server cannot be read, so that its return is logged.
    server_lost: bool,
    taking_over: bool,
    tokens: Option<calloop::channel::Sender<TokenRequest>>,
    /// Held so the files stay watched.
    _watches: [Option<notify::RecommendedWatcher>; 2],
    /// What was last written to the log about the icon and the popup.
    logged: (String, String),
}

/// Reports writes of the file `name` in `folder` as `message`.
fn watch(
    folder: &std::path::Path,
    name: &'static str,
    message: Message,
) -> (Option<notify::RecommendedWatcher>, Task<Message>) {
    let (send, receive) = mpsc::unbounded();
    let watched = std::fs::create_dir_all(folder)
        .map_err(notify::Error::io)
        .and_then(|()| {
            let mut watcher =
                notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
                    let wrote = event.is_ok_and(|e| {
                        !e.kind.is_access() && e.paths.iter().any(|p| p.ends_with(name))
                    });
                    if wrote {
                        let _ = send.unbounded_send(());
                    }
                })?;
            watcher.watch(folder, RecursiveMode::NonRecursive)?;
            Ok(watcher)
        });
    let changes = Task::run(receive.map(move |()| message.clone()), cosmic::Action::App);
    match watched {
        Ok(watcher) => (Some(watcher), changes),
        Err(_) => {
            cosmic_ext_log::warning!("watch-failed", "applet: changes to {name} are not seen");
            (None, changes)
        }
    }
}

impl cosmic::Application for Applet {
    type Executor = cosmic::SingleThreadExecutor;
    type Flags = Flags;
    type Message = Message;
    const APP_ID: &'static str = APPLET_ID;

    fn core(&self) -> &Core {
        &self.core
    }

    fn core_mut(&mut self) -> &mut Core {
        &mut self.core
    }

    fn init(core: Core, flags: Flags) -> (Self, Task<Message>) {
        let (settings_watch, changes) =
            watch(&flags.settings, settings::NAME, Message::SettingsChanged);
        let (popup_watch, popups) = following::folder().map_or((None, Task::none()), |folder| {
            watch(&folder, following::POPUP, Message::Popups)
        });
        let (pictures, previews) = Pictures::start(flags.client.clone(), Message::Previewed);
        let (viewer, viewed) = Viewer::start(flags.client.clone(), Message::Viewer);
        // The state folder of the journal of deletions holds this too.
        let state = flags.journal.folder().parent().map(PathBuf::from);
        let (tell, told) = mpsc::unbounded();
        let notifier = state.map(|state| {
            Notifier::start(
                flags.client.clone(),
                state,
                flags.settings.clone(),
                move |speaks| {
                    let _ = tell.unbounded_send(speaks);
                },
            )
        });
        let speaking = Task::run(told.map(Message::Speaks), cosmic::Action::App);
        let (send, receive) = mpsc::unbounded();
        let worker = Worker::start(flags.client, flags.journal, flags.bus, move |reply| {
            let _ = send.unbounded_send(reply);
        });
        let replies = Task::run(
            receive.map(|reply| Message::Reply(Arc::new(Mutex::new(Some(reply))))),
            cosmic::Action::App,
        );
        let applet = Applet {
            core,
            popup_id: None,
            over: false,
            screens: HashMap::new(),
            popup: Popup::default(),
            model: Model::default(),
            settings: Settings::load(&flags.settings),
            settings_folder: flags.settings,
            pictures,
            viewer,
            note: None,
            notes: 0,
            deleted_at: None,
            worker,
            deletions: 0,
            notifier,
            small: Small::default(),
            small_id: None,
            small_over: false,
            popup_open: Following::new(following::POPUP),
            speaks: false,
            waking: false,
            ending: (0, false),
            reading: None,
            server_lost: false,
            taking_over: false,
            tokens: None,
            _watches: [settings_watch, popup_watch],
            logged: Default::default(),
        };
        cosmic_ext_log::debug!("ready", "applet: started");
        (
            applet,
            Task::batch([replies, previews, changes, popups, viewed, speaking]),
        )
    }

    fn on_close_requested(&self, id: surface::Id) -> Option<Message> {
        if self.small_id == Some(id) {
            return Some(Message::Gone(id));
        }
        Some(Message::PopupClosed(id))
    }

    fn subscription(&self) -> Subscription<Message> {
        let tokens = activation_token_subscription(0).map(Message::Token);
        let events = event::listen_with(|event, _, id| match event {
            Event::PlatformSpecific(PlatformSpecific::Wayland(wayland::Event::Layer(
                wayland::LayerEvent::Done,
                _,
                id,
            ))) => Some(Message::Gone(id)),
            // The popup says nothing itself when the pointer leaves its surface.
            Event::Mouse(mouse::Event::CursorLeft) => Some(Message::Left(id)),
            Event::Keyboard(keyboard::Event::KeyPressed {
                key: Key::Named(Named::Escape),
                ..
            }) => Some(Message::Escape),
            Event::PlatformSpecific(PlatformSpecific::Wayland(wayland::Event::Output(
                change,
                output,
            ))) => {
                let height = |info: OutputInfo| info.logical_size.map(|(_, h)| h);
                let id = output.id().protocol_id();
                match change {
                    wayland::OutputEvent::Created(info) => {
                        Some(Message::Screen(id, info.and_then(height)))
                    }
                    wayland::OutputEvent::InfoUpdate(info) => {
                        Some(Message::Screen(id, height(info)))
                    }
                    wayland::OutputEvent::Removed => Some(Message::Screen(id, None)),
                }
            }
            _ => None,
        });
        Subscription::batch([tokens, events])
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        let task = self.handle(message);
        self.popup_open.hold(self.popup_id.is_some());
        let small = self.small_window();
        self.follow();
        Task::batch([task, small])
    }

    fn view(&self) -> Element<'_, Message> {
        view::panel(self)
    }

    fn view_window(&self, id: surface::Id) -> Element<'_, Message> {
        if self.small_id == Some(id) {
            return window::view(self);
        }
        widget::space::horizontal().into()
    }

    fn style(&self) -> Option<cosmic::iced::theme::Style> {
        Some(cosmic::applet::style())
    }
}

impl Applet {
    pub(super) fn core_ref(&self) -> &Core {
        &self.core
    }

    pub(super) fn popup_id(&self) -> Option<surface::Id> {
        self.popup_id
    }

    pub(super) fn can_preview(&self, job: &Job) -> bool {
        self.viewer.can_preview(job, false)
    }

    pub(super) fn note(&self, id: i32) -> Option<&str> {
        self.note
            .as_ref()
            .filter(|n| n.0 == id)
            .map(|n| n.1.as_str())
    }

    /// The popup goes once the document is shown; what keeps it from being shown is said
    /// under the job's title.
    fn viewed(&mut self, event: viewer::Event) -> Task<Message> {
        let (key, words) = match event {
            viewer::Event::Done(_) => {
                self.note = None;
                return self.close_popup();
            }
            viewer::Event::Canceled(_) => {
                self.note = None;
                return Task::none();
            }
            viewer::Event::Slow(key) => (key, fl!("document-getting")),
            viewer::Event::Failed(key, why) => (key, why.words()),
        };
        self.note = Some((key.0, words));
        self.notes += 1;
        let number = self.notes;
        let stay = if matches!(event, viewer::Event::Slow(_)) {
            GETTING_FOR
        } else {
            SAY_FOR
        };
        cosmic::task::future(async move {
            tokio::time::sleep(stay).await;
            Message::NoteExpired(number)
        })
    }

    fn close_popup(&mut self) -> Task<Message> {
        match self.popup_id {
            Some(id) => cosmic::task::message(cosmic::Action::Surface(destroy_popup(id))),
            None => Task::none(),
        }
    }

    fn open(&mut self, at: Rectangle) -> Task<Message> {
        if let Some(id) = self.popup_id {
            return cosmic::task::message(cosmic::Action::Surface(destroy_popup(id)));
        }
        let id = surface::Id::unique();
        self.popup_id = Some(id);
        self.over = false;
        self.popup.sections.clear();
        cosmic_ext_log::debug!("popup", "applet: popup opened");
        view::open_popup(id, at)
    }

    /// Whether this applet may show the small window now.
    fn may_show(&self) -> bool {
        self.settings.small_window && self.speaks && !following::in_use(following::POPUP)
    }

    /// Brings the small window up to the model, and starts the timers it needs.
    fn small_window(&mut self) -> Task<Message> {
        self.small.refresh(
            &self.model,
            Instant::now(),
            || following::in_use(following::WINDOW),
            self.small_over,
        );
        let mut tasks = Vec::new();
        if self.small.is_waiting() && !self.waking {
            self.waking = true;
            tasks.push(after(small::AFTER, Message::SmallDue));
        }
        if self.small.done().is_some() && self.ending.0 != self.small.endings {
            self.ending = (self.small.endings, false);
            tasks.push(after(
                small::DONE_FOR,
                Message::SmallDone(self.small.endings),
            ));
        }
        let shows = self.small.is_open() && self.may_show();
        match self.small_id {
            None if shows => {
                let id = surface::Id::unique();
                self.small_id = Some(id);
                cosmic_ext_log::debug!("small-window", "applet: small window opened");
                tasks.push(window::open(id, self.core.applet.anchor));
            }
            Some(id) if !shows => {
                self.small_id = None;
                self.small_over = false;
                cosmic_ext_log::debug!("small-window", "applet: small window closed");
                tasks.push(window::close(id));
            }
            _ => {}
        }
        // The applet that shows it may end; this one then takes over, also while nothing changes.
        if !self.speaks && !self.taking_over && self.has_work() {
            self.taking_over = true;
            tasks.push(after(TAKE_OVER_EVERY, Message::TakeOver));
        }
        Task::batch(tasks)
    }

    /// A job of this user's is waiting or printing.
    fn has_work(&self) -> bool {
        self.reading.as_ref().is_some_and(|snapshot| {
            let jobs = &snapshot.jobs;
            jobs.iter()
                .any(|j| j.mine && matches!(j.state, JobState::Pending | JobState::Processing))
        })
    }

    /// A reading of the server: the small window takes it in first, so that what it shows is
    /// not told as well.
    fn read(&mut self, snapshot: Snapshot) {
        let showing = self.small_id.is_some();
        self.model.update(snapshot.clone());
        let may_show = self.may_show();
        self.small.refresh(
            &self.model,
            Instant::now(),
            || following::in_use(following::WINDOW),
            self.small_over,
        );
        self.reading = Some(snapshot);
        let printers = self.model.printers.iter();
        let troubles = printers
            .filter(|p| {
                may_show
                    && self.small.covers(&self.model, &p.name, || {
                        following::in_use(following::WINDOW)
                    })
            })
            .map(|p| p.name.clone())
            .collect();
        let shown = Shown {
            finished: showing && !self.has_work(),
            troubles,
        };
        if let (Some(notifier), Some(snapshot)) = (&self.notifier, &self.reading) {
            notifier.look(snapshot, shown);
        }
    }

    /// Brings the popup and the pictures up to the model.
    fn follow(&mut self) {
        if self.popup_id.is_some() {
            self.popup.refresh(&self.model, self.over);
        }
        let shown = self.popup.jobs().chain(self.small.jobs());
        let shown: Vec<_> = shown.cloned().collect();
        for job in &shown {
            self.pictures.ask(job);
        }
        // Also with no popup: the pages of the job on a printer fill the bar on the panel.
        let printers = self.model.printers.iter();
        self.pictures
            .ask_printing(printers.flat_map(|p| self.model.queued(&p.name)));
        self.log();
    }

    /// Job numbers only: titles, users and printer names stay out of the log. A row whose job
    /// has left is written with a minus, one that can be taken back with a star.
    fn log(&mut self) {
        let face = self.face();
        let icon = match face {
            None => "none".to_string(),
            Some(face) => match face.badge {
                None => "plain".into(),
                Some(badge) => format!("{badge:?}"),
            },
        };
        if icon != self.logged.0 {
            cosmic_ext_log::debug!("icon", "applet: icon {icon}");
            self.logged.0 = icon;
        }
        let rows = self.popup.sections.iter().flat_map(|s| &s.rows).map(|r| {
            let mark = if self.model.pending(r.job.id).is_some() {
                "*"
            } else if r.gone {
                "-"
            } else {
                ""
            };
            format!("{mark}{}", r.job.id)
        });
        let rows = rows.collect::<Vec<_>>().join(",");
        if rows != self.logged.1 {
            cosmic_ext_log::debug!("rows", "applet: rows {rows}");
            self.logged.1 = rows;
        }
    }

    pub(super) fn face(&self) -> Option<crate::popup::Face> {
        crate::popup::face(&self.model, self.settings.icon, |job| {
            self.pictures.pages(job)
        })
    }

    /// "Printed" goes once its time is up and the pointer is not on it.
    fn end_small(&mut self) {
        if self.ending.1 && !self.small_over && self.small.done().is_some() {
            self.small.end();
        }
    }

    fn ask(&mut self, act: Act) -> Task<Message> {
        self.worker.ask(act);
        Task::none()
    }

    fn reply(&mut self, reply: Reply) -> Task<Message> {
        match reply {
            // The popup lists every printer.
            Reply::Usual(_) => {}
            Reply::Update(Update::Now(snapshot)) => {
                if std::mem::take(&mut self.server_lost) {
                    cosmic_ext_log::info!("server-back", "The print server answers again");
                }
                self.read(snapshot);
                if self.popup.wants_finished() || self.small.wants_finished() {
                    self.worker.ask(Act::ReadFinished);
                }
                let listed: Vec<_> = self
                    .model
                    .printers
                    .iter()
                    .flat_map(|p| self.model.listed(&p.name))
                    .chain(self.popup.jobs())
                    .chain(self.small.jobs())
                    .cloned()
                    .collect();
                self.pictures.keep(listed.iter());
            }
            Reply::Update(Update::Lost(e)) => {
                if !std::mem::replace(&mut self.server_lost, true) {
                    cosmic_ext_log::warning!(
                        "server-lost",
                        "The print server cannot be read: {}",
                        e.for_log()
                    );
                }
                self.model.lost();
                self.popup.sections.clear();
                self.small.forget();
                self.reading = None;
            }
            Reply::Finished(jobs) => {
                self.model.set_finished(jobs);
                let pictures = &self.pictures;
                self.small.resolve(&self.model, |job| pictures.pages(job));
            }
            Reply::NotDeleted(ids) => self.model.not_deleted(&ids),
            Reply::Failed(e, asked) => {
                self.model.refused();
                if self.popup_id.is_some() || self.small_id.is_some() {
                    let number = self.popup.say(words_for(&e, asked));
                    return cosmic::task::future(async move {
                        tokio::time::sleep(SAY_FOR).await;
                        Message::SaidExpired(number)
                    });
                }
            }
        }
        Task::none()
    }

    /// Starts the queue window and closes the popup.
    fn start(&mut self) -> Task<Message> {
        match &self.tokens {
            Some(tokens) => {
                let _ = tokens.send(TokenRequest {
                    app_id: APPLET_ID.into(),
                    exec: String::new(),
                });
            }
            None => launch::queue(None, None),
        }
        self.close_popup()
    }

    fn handle(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Reply(reply) => match reply.lock().ok().and_then(|mut r| r.take()) {
                Some(reply) => self.reply(reply),
                None => Task::none(),
            },
            Message::Previewed(key, preview) => {
                self.pictures.read(key, &preview);
                if let Some(pages) = preview.pages {
                    let (id, created) = key;
                    self.worker.ask(Act::FilePages { id, created, pages });
                }
                Task::none()
            }
            Message::Surface(action) => cosmic::task::message(cosmic::Action::Surface(action)),
            Message::Open(at) => self.open(at),
            Message::PopupClosed(id) => {
                if self.popup_id == Some(id) {
                    self.popup_id = None;
                    self.over = false;
                    self.popup.sections.clear();
                    self.popup.hush();
                    // A failed picture is tried again the next time the popup opens.
                    self.pictures.forget_failed();
                    cosmic_ext_log::debug!("popup", "applet: popup closed");
                }
                Task::none()
            }
            Message::Screen(id, height) => {
                match height {
                    Some(height) => self.screens.insert(id, height),
                    None => self.screens.remove(&id),
                };
                Task::none()
            }
            Message::Over(over) => {
                self.over = over;
                Task::none()
            }
            Message::Left(id) => {
                if self.popup_id == Some(id) {
                    self.over = false;
                }
                if self.small_id == Some(id) {
                    self.small_over = false;
                    self.end_small();
                }
                Task::none()
            }
            Message::Hold(id) => self.ask(Act::Hold(vec![id])),
            Message::Release(id) => self.ask(Act::Release(vec![id])),
            Message::PrintAgain(id) => {
                let act = self.model.print_again(id);
                self.ask(act)
            }
            Message::Delete(id) => {
                let Some(act) = self.model.delete(&[id]) else {
                    return Task::none();
                };
                self.worker.ask(act);
                self.deleted_at = Some((id, Instant::now()));
                self.deletions += 1;
                let number = self.deletions;
                cosmic::task::future(async move {
                    tokio::time::sleep(UNDO_FOR).await;
                    Message::Expired(number)
                })
            }
            Message::Undo(id) if second_press(self.deleted_at, id, Instant::now()) => Task::none(),
            Message::Undo(id) => match self.model.undo_one(id) {
                Some(act) => self.ask(act),
                None => Task::none(),
            },
            Message::Expired(number) => {
                if number == self.deletions
                    && let Some(act) = self.model.commit()
                {
                    self.worker.ask(act);
                }
                Task::none()
            }
            Message::Pause(printer) => self.ask(Act::Pause(printer)),
            Message::Resume(printer) => self.ask(Act::Resume(printer)),
            Message::OpenQueue => self.start(),
            Message::Token(update) => {
                match update {
                    TokenUpdate::Init(tokens) => self.tokens = Some(tokens),
                    TokenUpdate::Finished => self.tokens = None,
                    TokenUpdate::ActivationToken { token, .. } => {
                        launch::queue(None, token.as_deref())
                    }
                }
                Task::none()
            }
            Message::SettingsChanged => {
                self.settings = Settings::load(&self.settings_folder);
                Task::none()
            }
            Message::Escape => self.close_popup(),
            Message::Speaks(speaks) => {
                self.speaks = speaks;
                Task::none()
            }
            // Every update looks whether the small window may show.
            Message::Popups => Task::none(),
            Message::Gone(id) => {
                if self.small_id == Some(id) {
                    self.small_id = None;
                    self.small_over = false;
                }
                Task::none()
            }
            Message::SmallDue => {
                self.waking = false;
                Task::none()
            }
            Message::SmallDone(number) => {
                if number == self.ending.0 {
                    self.ending.1 = true;
                    self.end_small();
                }
                Task::none()
            }
            Message::SmallOver(over) => {
                self.small_over = over;
                self.end_small();
                Task::none()
            }
            Message::SmallClose => {
                self.small.close();
                Task::none()
            }
            // The window that opens follows the jobs from here.
            Message::SmallOpenQueue => {
                self.small.close();
                self.start()
            }
            Message::TakeOver => {
                self.taking_over = false;
                if let (Some(notifier), Some(snapshot)) = (&self.notifier, &self.reading) {
                    notifier.look(snapshot, Shown::default());
                }
                Task::none()
            }
            Message::Peek(id) => {
                if let Some(job) = self.popup.jobs().find(|j| j.id == id) {
                    self.viewer.preview(job);
                }
                Task::none()
            }
            Message::Viewer(event) => self.viewed(event),
            Message::SaidExpired(number) => {
                self.popup.unsay(number);
                Task::none()
            }
            Message::NoteExpired(number) => {
                if number == self.notes {
                    self.note = None;
                }
                Task::none()
            }
        }
    }
}

fn after(wait: Duration, message: Message) -> Task<Message> {
    cosmic::task::future(async move {
        tokio::time::sleep(wait).await;
        message
    })
}

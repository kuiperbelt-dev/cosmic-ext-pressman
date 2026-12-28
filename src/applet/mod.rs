//! The panel applet: an icon while there are jobs, and a popup with each printer's queue.
//!
//! It works the print server through the same model and worker as the window.

mod view;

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
use cosmic::iced::core::window;
use cosmic::iced::event::{self, Event, PlatformSpecific, wayland};
use cosmic::iced::futures::StreamExt;
use cosmic::iced::futures::channel::mpsc;
use cosmic::iced::{Rectangle, Subscription, keyboard, mouse};
use cosmic::surface::action::destroy_popup;
use cosmic::{Element, widget};
use notify::{RecursiveMode, Watcher as _};
use print_queue_core::{Bus, Client, Job, Journal, Update};

use crate::model::Model;
use crate::notifier::Notifier;
use crate::pictures::Pictures;
use crate::popup::{Popup, second_press};
use crate::preview::{Key as FileKey, Preview};
use crate::settings::{self, Settings};
use crate::ui::words_for;
use crate::viewer::{self, Viewer};
use crate::worker::{Act, Reply, Worker};
use crate::{APPLET_ID, PRINTER_SETTINGS, UNDO_FOR, clock, fl, launch, on_path};

/// Runs the applet in the panel.
pub fn run() -> cosmic::iced::Result {
    fl::init();
    if let Err(e) = crate::panel::rename() {
        say!(
            "{} applet: its name in the panel was not changed: {e}",
            clock()
        );
    }
    let client = Client::from_env();
    say!("{} applet: print server {}", clock(), client.server());
    let (Some(journal), Some(settings)) = (Journal::for_user(), Settings::folder()) else {
        say!("{} applet: no home folder for the app's own files", clock());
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
    PopupClosed(window::Id),
    /// A screen was added or changed, with its height, or removed.
    Screen(u32, Option<i32>),
    /// The pointer came onto the popup or left it.
    Over(bool),
    /// The pointer has left a window.
    Left(window::Id),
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
    PrinterSettings,
    Token(TokenUpdate),
    SettingsChanged,
    Escape,
}

pub struct Applet {
    core: Core,
    popup_id: Option<window::Id>,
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
    /// The printer program was asked for and is not installed.
    pub settings_missing: bool,
    worker: Worker,
    /// Counts deletions, so that the timer of an earlier one does not end a later one.
    deletions: u64,
    /// The only sender of notifications: the window has none.
    notifier: Option<Notifier>,
    tokens: Option<calloop::channel::Sender<TokenRequest>>,
    /// Held so the settings file stays watched.
    _watch: Option<notify::RecommendedWatcher>,
    /// What was last written to the log about the icon and the popup.
    logged: (String, String),
}

/// Reports writes of the settings file.
fn watch_settings(folder: &std::path::Path) -> (Option<notify::RecommendedWatcher>, Task<Message>) {
    let (send, receive) = mpsc::unbounded();
    let watched = std::fs::create_dir_all(folder)
        .map_err(notify::Error::io)
        .and_then(|()| {
            let mut watcher =
                notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
                    let wrote = event.is_ok_and(|e| {
                        !e.kind.is_access() && e.paths.iter().any(|p| p.ends_with(settings::NAME))
                    });
                    if wrote {
                        let _ = send.unbounded_send(());
                    }
                })?;
            watcher.watch(folder, RecursiveMode::NonRecursive)?;
            Ok(watcher)
        });
    let changes = Task::run(
        receive.map(|()| Message::SettingsChanged),
        cosmic::Action::App,
    );
    match watched {
        Ok(watcher) => (Some(watcher), changes),
        Err(e) => {
            say!("{} applet: the settings are not watched: {e}", clock());
            (None, changes)
        }
    }
}

/// The printer settings when `program` names them, else the queue window.
fn launch_program(program: &str, token: Option<&str>) {
    if program == PRINTER_SETTINGS {
        launch::printer_settings(token);
    } else {
        launch::queue(None, token);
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
        let (watch, changes) = watch_settings(&flags.settings);
        let (pictures, previews) = Pictures::start(flags.client.clone(), Message::Previewed);
        let (viewer, viewed) = Viewer::start(flags.client.clone(), Message::Viewer);
        // The state folder of the journal of deletions holds this too.
        let state = flags.journal.folder().parent().map(PathBuf::from);
        let notifier =
            state.map(|state| Notifier::start(flags.client.clone(), state, flags.settings.clone()));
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
            settings_missing: false,
            worker,
            deletions: 0,
            notifier,
            tokens: None,
            _watch: watch,
            logged: Default::default(),
        };
        say!("{} applet: started", clock());
        (applet, Task::batch([replies, previews, changes, viewed]))
    }

    fn on_close_requested(&self, id: window::Id) -> Option<Message> {
        Some(Message::PopupClosed(id))
    }

    fn subscription(&self) -> Subscription<Message> {
        let tokens = activation_token_subscription(0).map(Message::Token);
        let events = event::listen_with(|event, _, id| match event {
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
        self.follow();
        task
    }

    fn view(&self) -> Element<'_, Message> {
        view::panel(self)
    }

    fn view_window(&self, _id: window::Id) -> Element<'_, Message> {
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

    pub(super) fn popup_id(&self) -> Option<window::Id> {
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
        let id = window::Id::unique();
        self.popup_id = Some(id);
        self.over = false;
        self.popup.sections.clear();
        say!("{} applet: popup opened", clock());
        view::open_popup(id, at)
    }

    /// Brings the popup and the pictures up to the model.
    fn follow(&mut self) {
        if self.popup_id.is_some() {
            self.popup.refresh(&self.model, self.over);
        }
        let shown: Vec<_> = self.popup.jobs().cloned().collect();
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
            say!("{} applet: icon {icon}", clock());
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
            say!("{} applet: rows {rows}", clock());
            self.logged.1 = rows;
        }
    }

    pub(super) fn face(&self) -> Option<crate::popup::Face> {
        crate::popup::face(&self.model, self.settings.icon, |job| {
            self.pictures.pages(job)
        })
    }

    fn ask(&mut self, act: Act) -> Task<Message> {
        self.worker.ask(act);
        Task::none()
    }

    fn reply(&mut self, reply: Reply) -> Task<Message> {
        match reply {
            Reply::Update(Update::Now(snapshot)) => {
                if let Some(notifier) = &self.notifier {
                    notifier.look(&snapshot);
                }
                self.model.update(snapshot);
                if self.popup.wants_finished() {
                    self.worker.ask(Act::ReadFinished);
                }
                let listed: Vec<_> = self
                    .model
                    .printers
                    .iter()
                    .flat_map(|p| self.model.listed(&p.name))
                    .chain(self.popup.jobs())
                    .cloned()
                    .collect();
                self.pictures.keep(listed.iter());
            }
            Reply::Update(Update::Lost(e)) => {
                say!("{} applet: {e}", clock());
                self.model.lost();
                self.popup.sections.clear();
            }
            Reply::Finished(jobs) => self.model.set_finished(jobs),
            Reply::NotDeleted(ids) => self.model.not_deleted(&ids),
            Reply::Failed(e, asked) => {
                self.model.refused();
                if self.popup_id.is_some() {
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

    /// Starts the queue window, or with `program` naming it the printer settings, and closes
    /// the popup.
    fn start(&mut self, program: &str) -> Task<Message> {
        match &self.tokens {
            // The request's `exec` comes back with the token and says what it is for.
            Some(tokens) => {
                let _ = tokens.send(TokenRequest {
                    app_id: APPLET_ID.into(),
                    exec: program.into(),
                });
            }
            None => launch_program(program, None),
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
                    self.settings_missing = false;
                    self.popup.sections.clear();
                    self.popup.hush();
                    // A failed picture is tried again the next time the popup opens.
                    self.pictures.forget_failed();
                    say!("{} applet: popup closed", clock());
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
            Message::OpenQueue => self.start(""),
            Message::PrinterSettings => {
                self.settings_missing = !on_path(PRINTER_SETTINGS);
                if self.settings_missing {
                    Task::none()
                } else {
                    self.start(PRINTER_SETTINGS)
                }
            }
            Message::Token(update) => {
                match update {
                    TokenUpdate::Init(tokens) => self.tokens = Some(tokens),
                    TokenUpdate::Finished => self.tokens = None,
                    TokenUpdate::ActivationToken { token, exec } => {
                        launch_program(&exec, token.as_deref())
                    }
                }
                Task::none()
            }
            Message::SettingsChanged => {
                self.settings = Settings::load(&self.settings_folder);
                Task::none()
            }
            Message::Escape => self.close_popup(),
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

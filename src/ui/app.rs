//! The window's loop: what is pressed goes to the model and the worker, what the worker says
//! comes back as messages.

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Duration;

use cosmic::app::{Core, Task};
use cosmic::iced::core::keyboard::{Key, Modifiers, key::Named};
use cosmic::iced::event::{self, Event};
use cosmic::iced::futures::StreamExt;
use cosmic::iced::futures::channel::mpsc;
use cosmic::iced::widget::scrollable::{AbsoluteOffset, Viewport, scroll_by};
use cosmic::iced::{Point, Rectangle, Subscription, keyboard, mouse, window};
use cosmic::widget::menu::key_bind::Modifier;
use cosmic::widget::menu::{self, KeyBind};
use cosmic::widget::segmented_button::{self, SingleSelectModel};
use cosmic::widget::toaster::{self, Toast, ToastId, Toasts};
use cosmic::{Application, ApplicationExt, Element, widget};
use cosmic_ext_parts::drawer as side;
use cosmic_ext_parts::feedback::feedback_link;
use cosmic_ext_parts::menus::Menus;
use pressman_core::{Bus, Client, Error, Job, Journal, Update, job_controls};

use super::setting::SetupMessage;
use super::{drawer, layout, rows, setting_view, view};
use crate::following::{self, Following};
use crate::keys::{self, Command};
use crate::model::{Model, Move, Notice, Tab};
use crate::pictures::Pictures;
use crate::preview::{Key as FileKey, Preview};
use crate::settings::{Icon, Settings};
use crate::setup::Setting;
use crate::setup_worker::Setter;
use crate::viewer::{self, Viewer};
use crate::worker::{Act, Asked, Reply, Worker};
use crate::{UNDO_FOR, fl, launch};

/// What a toast's button sends.
pub(super) type ToastAction = Box<dyn Fn(ToastId) -> Message>;
/// How long a failure is said.
const SAY_FOR: Duration = Duration::from_secs(5);
/// How long it is said that a document is on its way, at most.
const GETTING_FOR: Duration = Duration::from_secs(120);
/// A press moved this far is a drag.
const DRAG: f32 = 6.0;
/// Rows from the top of a list whose files are read.
const PICTURED: usize = 60;
/// Between steps of the scrolling of a drag held at an edge.
const SCROLL_EVERY: Duration = Duration::from_millis(30);
/// The action a second start asks this window for, with a printer's queue name.
pub const SHOW_PRINTER: &str = "show-printer";
pub struct Flags {
    pub client: Client,
    pub journal: Journal,
    pub bus: Bus,
    /// The folder of the settings file.
    pub settings: PathBuf,
    /// The queue name of the printer to show.
    pub printer: Option<String>,
}

/// The name of [`SHOW_PRINTER`], as a second start sends it.
#[derive(Clone, Copy, Debug)]
pub struct ShowPrinter;

impl std::fmt::Display for ShowPrinter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(SHOW_PRINTER)
    }
}

impl cosmic::app::CosmicFlags for Flags {
    type SubCommand = ShowPrinter;
    type Args = Vec<String>;

    fn action(&self) -> Option<&ShowPrinter> {
        self.printer.as_ref().map(|_| &ShowPrinter)
    }

    fn args(&self) -> Vec<&str> {
        self.printer.iter().map(String::as_str).collect()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Drawer {
    Job(i32),
    Printer,
    Settings,
    Shortcuts,
    About,
}

#[derive(Clone, Debug)]
pub enum Message {
    /// Replies are not `Clone`, which messages have to be: each is taken out once.
    Reply(std::sync::Arc<std::sync::Mutex<Option<Reply>>>),
    Command(Command),
    Key {
        key: Key,
        modifiers: Modifiers,
        repeat: bool,
        captured: bool,
    },
    Printer(String),
    Hold(i32),
    Release(i32),
    Delete(i32),
    Pause,
    Resume,
    Setup(SetupMessage),
    /// Opens the desktop's page for the panel's applets.
    AddToPanel,
    /// The window has the keyboard again.
    Focused,
    Unfocused,
    SmallWindow(bool),
    /// Asks the print server again, ahead of the watcher's own next try.
    LookAgain,
    PrintTestPage,
    PrintAgain(i32),
    Tab(segmented_button::Entity),
    IconChoice(segmented_button::Entity),
    Notify(bool),
    PrinterInfo,
    CloseDrawer,
    Link(String),
    ToastUndo(ToastId),
    ToastClose(ToastId),
    /// The time of the toast of this number is up.
    ToastExpired(u64, ToastId),
    Surface(cosmic::surface::Action<Message>),
    Previewed(FileKey, std::sync::Arc<Preview>),
    /// The picture of a job was pressed.
    Peek(i32),
    Viewer(viewer::Event),
    Modifiers(Modifiers),
    RowPress(i32),
    RowMenu(i32),
    /// Where the pointer is, counted from the top of the list's content.
    Pointer(Point),
    /// The pointer came onto the list or left it.
    OverList(bool),
    /// The left button went up, wherever.
    Released,
    /// Where the pointer is in the window.
    Moved(Point),
    /// The list has scrolled, or its size has changed.
    Scrolled(Viewport),
    /// Time for a drag held at an edge of the list to scroll it.
    DragScroll,
    CloseMenu,
    /// The bar under a selection.
    HoldSelected,
    ReleaseSelected,
    Quit,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MenuAction(pub Command);

impl menu::Action for MenuAction {
    type Message = Message;

    fn message(&self) -> Message {
        Message::Command(self.0)
    }
}

/// The menu of a row, open at a point of the list's content.
pub struct RowMenu {
    pub at: Point,
    /// The entry the keyboard is on.
    pub cursor: Option<usize>,
}

pub struct Drag {
    pub id: i32,
    from: Point,
    /// The pointer has moved far enough.
    pub active: bool,
}

pub struct App {
    core: Core,
    /// The width of the window.
    window_w: f32,
    pictures: Pictures,
    viewer: Viewer,
    /// The number of the toast that says a document is on its way.
    getting: Option<u64>,
    pub drawer: Option<Drawer>,
    /// The job of the job drawer, as last seen.
    drawer_job: Option<Job>,
    about: cosmic::widget::about::About,
    pub tabs: SingleSelectModel,
    pub settings: Settings,
    settings_folder: PathBuf,
    pub icon_choice: SingleSelectModel,
    /// The applet is in no panel, so there is no icon and no notification.
    pub not_in_panel: bool,
    pub model: Model,
    pub(super) worker: Worker,
    pub(super) setter: Setter,
    pub(super) setting: Setting,
    /// The keys as the menu bar prints them.
    pub menu_keys: HashMap<KeyBind, MenuAction>,
    pub(super) menus: Menus<Message>,
    toasts: Toasts<Message>,
    /// Counts what was said, so that the timer of an earlier toast does not end a later one.
    said: u64,
    /// The rows last written to the log.
    logged: String,
    /// Set while the server cannot be read, so that its return is logged.
    server_lost: bool,
    modifiers: Modifiers,
    pub pointer: Point,
    pub over_list: bool,
    pub menu: Option<RowMenu>,
    pub drag: Option<Drag>,
    pub list_id: widget::Id,
    /// The pointer's height in the window.
    cursor_y: f32,
    /// Where the list is in the window and how far it is scrolled, once it is longer than that.
    list_at: Option<(Rectangle, f32)>,
    /// Tells the applet that this window is in use.
    following: Following,
}

fn activate<T: Copy + PartialEq + 'static>(model: &mut SingleSelectModel, wanted: T) {
    let found = model.iter().find(|&e| model.data::<T>(e) == Some(&wanted));
    if let Some(entity) = found {
        model.activate(entity);
    }
}

fn about() -> cosmic::widget::about::About {
    let repository = env!("CARGO_PKG_REPOSITORY");
    cosmic::widget::about::About::default()
        .name(crate::APP_NAME)
        .icon(widget::icon::from_svg_bytes(
            include_bytes!("../../res/dev.kuiperbelt.Pressman.svg").as_slice(),
        ))
        // The developer name in the metainfo file.
        .author("Preston Brown")
        .version(env!("CARGO_PKG_VERSION"))
        .comments(fl!("about-comments"))
        .license(env!("CARGO_PKG_LICENSE"))
        .license_url("https://spdx.org/licenses/GPL-3.0-or-later.html")
        .links([
            (fl!("about-repository"), repository.to_owned()),
            (
                fl!("about-feedback"),
                feedback_link("pressman", env!("CARGO_PKG_VERSION")),
            ),
        ])
}

/// What is said when something asked for was refused, in the window and in the panel popup.
pub(crate) fn words_for(error: &Error, asked: Asked) -> String {
    match error {
        Error::NotAllowed if asked == Asked::Move => fl!("error-move-admin"),
        Error::NotAllowed if asked == Asked::Pause => fl!("error-pause-admin"),
        Error::NotAllowed if asked == Asked::Resume => fl!("error-resume-admin"),
        Error::NotAllowed => fl!("error-not-allowed"),
        Error::NotPossible => fl!("error-not-possible"),
        Error::NotFound => fl!("error-not-found"),
        Error::Blocked(_) => fl!("error-no-room"),
        Error::Unreachable(_) => fl!("error-server"),
        _ => fl!("error-other"),
    }
}

impl Application for App {
    type Executor = cosmic::executor::Default;
    type Flags = Flags;
    type Message = Message;
    const APP_ID: &'static str = crate::APP_ID;

    fn core(&self) -> &Core {
        &self.core
    }

    fn core_mut(&mut self) -> &mut Core {
        &mut self.core
    }

    fn init(core: Core, flags: Flags) -> (Self, Task<Message>) {
        // A menu entry has room for one key, so Quit is shown with Ctrl+Q alone.
        let keys = keys::table()
            .into_iter()
            .filter(|(_, bind)| {
                !(bind.modifiers == [Modifier::Ctrl] && *bind == keys::close_window())
            })
            .map(|(command, bind)| (bind, MenuAction(command)))
            .collect();
        let menu_keys = cosmic_keylabel::for_menus(&keys);
        let settings = Settings::load(&flags.settings);
        let tabs = segmented_button::Model::builder()
            .insert(|b| b.text(fl!("queue")).data(Tab::Queue).activate())
            // The no-break space is room for the "y": the selected, bold label is cut at its
            // last letter's advance, which the letter reaches past.
            .insert(|b| {
                b.text(format!("{}\u{a0}", fl!("history")))
                    .data(Tab::Finished)
            })
            .insert(|b| b.text(fl!("setup")).data(Tab::Setup))
            .build();
        let mut icon_choice = segmented_button::Model::builder()
            .insert(|b| {
                b.text(drawer::icon_words(Icon::WhilePrinting))
                    .data(Icon::WhilePrinting)
            })
            .insert(|b| b.text(drawer::icon_words(Icon::Always)).data(Icon::Always))
            .build();
        activate(&mut icon_choice, settings.icon);
        let (pictures, previews) = Pictures::start(flags.client.clone(), Message::Previewed);
        let (viewer, viewed) = Viewer::start(flags.client.clone(), Message::Viewer);
        let (heard, answers) = mpsc::unbounded();
        let setter = Setter::start(flags.client.clone(), flags.bus.clone(), move |reply| {
            let _ = heard.unbounded_send(reply);
        });
        let answers = Task::run(
            answers.map(|reply| Message::Setup(SetupMessage::Reply(Box::new(reply)))),
            cosmic::Action::App,
        );
        let (send, receive) = mpsc::unbounded();
        let worker = Worker::start(flags.client, flags.journal, flags.bus, move |reply| {
            let _ = send.unbounded_send(reply);
        });
        let replies = Task::run(
            receive.map(|reply| {
                Message::Reply(std::sync::Arc::new(std::sync::Mutex::new(Some(reply))))
            }),
            cosmic::Action::App,
        );
        let (menus, menu_actions) = Menus::new("pressman-menu");
        let mut app = App {
            core,
            window_w: 920.0,
            pictures,
            viewer,
            getting: None,
            drawer: None,
            drawer_job: None,
            about: about(),
            tabs,
            settings,
            settings_folder: flags.settings,
            icon_choice,
            not_in_panel: false,
            model: Model::default(),
            worker,
            setter,
            setting: Setting::default(),
            menu_keys,
            menus,
            toasts: Toasts::new(Message::ToastClose),
            said: 0,
            logged: String::new(),
            server_lost: false,
            modifiers: Modifiers::empty(),
            pointer: Point::ORIGIN,
            over_list: false,
            menu: None,
            drag: None,
            list_id: widget::Id::new("list"),
            cursor_y: 0.0,
            list_at: None,
            following: Following::new(following::WINDOW),
        };
        if let Some(printer) = &flags.printer {
            app.model.pick(printer);
        }
        app.look_at_panel();
        app.set_header_title(String::new());
        // Without a navigation bar its margin would stay at the left of a wide window.
        app.core.nav_bar_set_toggled(false);
        let title = match app.core.main_window_id() {
            Some(id) => app.set_window_title(crate::APP_NAME.into(), id),
            None => Task::none(),
        };
        cosmic_ext_log::debug!("ready", "started");
        (
            app,
            Task::batch([menu_actions, title, replies, answers, previews, viewed]),
        )
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        let task = self.handle(message);
        let dragging = self.drag.as_ref().is_some_and(|d| d.active);
        self.model
            .keep_places(self.over_list || self.menu.is_some() || dragging);
        let followed = self.follow_setup();
        self.log_rows();
        self.read_files();
        Task::batch([task, followed])
    }

    fn on_window_resize(&mut self, id: window::Id, width: f32, _height: f32) {
        if self.core.main_window_id() == Some(id) {
            self.window_w = width;
        }
    }

    fn on_app_exit(&mut self) -> Option<Message> {
        Some(Message::Quit)
    }

    fn on_close_requested(&self, id: window::Id) -> Option<Message> {
        self.menus.closed(id);
        (self.core.main_window_id() == Some(id)).then_some(Message::Quit)
    }

    fn subscription(&self) -> Subscription<Message> {
        let dragging = self.drag.as_ref().is_some_and(|d| d.active);
        let scrolling = if dragging {
            cosmic::iced::time::every(SCROLL_EVERY).map(|_| Message::DragScroll)
        } else {
            Subscription::none()
        };
        let events = event::listen_with(|event, status, _| match event {
            Event::Keyboard(keyboard::Event::ModifiersChanged(m)) => Some(Message::Modifiers(m)),
            Event::Window(window::Event::Focused) => Some(Message::Focused),
            Event::Window(window::Event::Unfocused) => Some(Message::Unfocused),
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                Some(Message::Released)
            }
            Event::Mouse(mouse::Event::CursorMoved { position }) => Some(Message::Moved(position)),
            Event::Keyboard(keyboard::Event::KeyPressed {
                key,
                modifiers,
                repeat,
                ..
            }) => Some(Message::Key {
                key,
                modifiers,
                repeat,
                captured: status == event::Status::Captured,
            }),
            _ => None,
        });
        Subscription::batch([events, scrolling])
    }

    fn dbus_activation(&mut self, message: cosmic::dbus_activation::Message) -> Task<Message> {
        // A second start: this window is the answer.
        self.pictures.forget_failed();
        if let cosmic::dbus_activation::Details::ActivateAction { action, args } = message.msg
            && action == SHOW_PRINTER
            && let [printer] = args.as_slice()
        {
            let printer = printer.clone();
            let task = self.update(Message::Printer(printer));
            return Task::batch([task, self.raise()]);
        }
        self.read_files();
        self.raise()
    }

    fn header_start(&self) -> Vec<Element<'_, Message>> {
        view::header_start(self)
    }

    fn header_center(&self) -> Vec<Element<'_, Message>> {
        view::header_center(self)
    }

    fn dialog(&self) -> Option<Element<'_, Message>> {
        setting_view::question(self)
    }

    fn view(&self) -> Element<'_, Message> {
        let content = toaster::toaster(&self.toasts, view::content(self));
        side::with(content, self.drawer_panel(), self.drawer_place())
    }
}

impl App {
    /// Whether the list of printers is beside the page; one printer needs none, but for adding another.
    pub(super) fn printers_listed(&self) -> bool {
        self.model.printers.len() > 1 || self.adding_printers()
    }

    fn drawer_place(&self) -> side::Place {
        layout::drawer_place(self.window_w, self.printers_listed())
    }

    /// How the content is laid out in the width the drawer leaves it.
    pub(super) fn form(&self) -> layout::Form {
        let open = self.drawer_panel().is_some();
        layout::Form::at(layout::content_room(
            self.window_w,
            self.printers_listed(),
            open,
        ))
    }

    fn drawer_panel(&self) -> Option<side::Drawer<'_, Message>> {
        let drawn = |content| side::drawer(content, fl!("close"), Message::CloseDrawer);
        Some(match self.drawer? {
            Drawer::Job(_) => {
                let job = self.drawer_job.as_ref()?;
                drawn(drawer::job(self, job)).title(crate::words::job_title(job))
            }
            Drawer::Printer => {
                let printer = self.model.printer()?;
                drawn(drawer::printer(printer)).title(printer.title.clone())
            }
            Drawer::Settings => drawn(drawer::settings(self)).title(fl!("settings-title")),
            Drawer::Shortcuts => drawn(drawer::shortcuts()).title(fl!("shortcuts-title")),
            Drawer::About => drawn(widget::about(&self.about, |url| {
                Message::Link(url.to_string())
            })),
        })
    }

    pub(super) fn core_ref(&self) -> &Core {
        &self.core
    }

    /// The pages in a job's file, when they could be counted.
    pub(super) fn pages(&self, job: &Job) -> Option<u32> {
        self.pictures.pages(job)
    }

    /// The first page of a job's file `height` high, or a sign for its kind.
    pub(super) fn picture<'a>(
        &'a self,
        job: &Job,
        height: f32,
        faint: bool,
    ) -> Element<'a, Message> {
        self.pictures.picture(job, height, faint)
    }

    /// Asks for the files of the jobs on screen.
    fn read_files(&mut self) {
        let finished = self.model.tab() == Tab::Finished;
        for row in self.model.rows.iter().take(PICTURED) {
            // A finished job's file may have been discarded.
            if !finished || row.job.file_kept {
                self.pictures.ask(&row.job);
            }
        }
        let printers = self.model.printers.iter();
        self.pictures
            .ask_printing(printers.flat_map(|p| self.model.queued(&p.name)));
    }

    /// The line under the list.
    pub(super) fn summary(&self) -> String {
        let selected = self.model.selection();
        let jobs: Vec<&Job> = self
            .model
            .rows
            .iter()
            .filter(|r| !r.gone && (selected.len() < 2 || selected.contains(&r.job.id)))
            .map(|r| &r.job)
            .collect();
        if jobs.is_empty() {
            return String::new();
        }
        if self.model.tab() == Tab::Finished {
            return fl!("jobs", count = jobs.len());
        }
        let mut words = if selected.len() < 2 {
            fl!("jobs", count = jobs.len())
        } else {
            fl!("selected", count = jobs.len())
        };
        let pages: Option<u32> = jobs.iter().map(|job| self.pages(job)).sum();
        if let Some(pages) = pages {
            words = format!("{words}, {}", fl!("pages", count = pages));
        }
        words
    }

    /// Job numbers only: titles, users and printer names stay out of the log. A row whose job
    /// has left is written with a minus.
    fn log_rows(&mut self) {
        let rows = self
            .model
            .rows
            .iter()
            .map(|r| format!("{}{}", if r.gone { "-" } else { "" }, r.job.id));
        let rows = rows.collect::<Vec<_>>().join(",");
        if rows != self.logged {
            cosmic_ext_log::debug!("rows", "rows {rows}");
            self.logged = rows;
        }
    }

    /// Reads whether the applet is in a panel.
    fn look_at_panel(&mut self) {
        self.not_in_panel = crate::panel::has_applet() == Some(false);
    }

    fn save_settings(&self) {
        if let Err(e) = self.settings.save(&self.settings_folder) {
            cosmic_ext_log::error!("save-failed", "The settings were not saved: {}", e.kind());
        }
    }

    fn follow_drawer(&mut self) {
        if let Some(Drawer::Job(id)) = self.drawer
            && let Some(job) = self.model.latest(id)
        {
            self.drawer_job = Some(job.clone());
        }
    }

    /// Opens a drawer, or closes it if it is the one that is open.
    fn toggle_drawer(&mut self, drawer: Drawer) {
        if self.drawer == Some(drawer) {
            self.close_drawer();
        } else {
            self.drawer = Some(drawer);
            self.follow_drawer();
        }
    }

    pub(super) fn close_drawer(&mut self) {
        self.drawer = None;
    }

    /// The jobs a drag of `id` takes along: the selection it is part of.
    pub(super) fn dragged(&self, id: i32) -> Vec<i32> {
        if self.model.selected.contains(&id) {
            let movable = self.model.movable();
            let mut ids = self.model.selection();
            ids.retain(|id| movable.contains(id));
            ids
        } else {
            vec![id]
        }
    }

    /// The selected jobs that have a control.
    pub(super) fn selected_that(
        &self,
        has: impl Fn(pressman_core::JobControls) -> bool,
    ) -> Vec<i32> {
        let Some(printer) = self.model.printer() else {
            return Vec::new();
        };
        let mut ids = self.model.selection();
        ids.retain(|&id| {
            self.model
                .job(id)
                .is_some_and(|job| has(job_controls(job, printer)))
        });
        ids
    }

    /// Whether a command of the menus would do anything.
    pub(super) fn enabled(&self, command: Command) -> bool {
        let ids = self.model.selection();
        match command {
            Command::MoveTo(_) => !self.selected_that(|c| c.move_to).is_empty(),
            Command::PrintNext => self.model.can_move(&ids, Move::Next),
            Command::MoveUp => self.model.can_move(&ids, Move::Up),
            Command::MoveDown => self.model.can_move(&ids, Move::Down),
            Command::HoldRelease => !self.selected_that(|c| c.hold || c.release).is_empty(),
            Command::Delete => !self.selected_that(|c| c.delete).is_empty(),
            Command::Undo => self.model.notice().is_some(),
            Command::Info => self.model.printer().is_some(),
            Command::AddPrinter => self.model.link == crate::model::Link::Up,
            Command::PrintEnvelope => true,
            Command::ShowSetup => self.model.printer().is_some(),
            Command::PauseResume => self.model.printer().is_some_and(|p| {
                let can = pressman_core::printer_controls(p);
                can.pause || can.resume
            }),
            Command::NextPrinter => self.model.printers.len() > 1,
            Command::PrintAgain => !self.selected_that(|c| c.print_again).is_empty(),
            Command::Preview => self.one_job().is_some_and(|job| self.can_preview(job)),
            Command::Open => self
                .one_job()
                .is_some_and(|job| self.viewer.can_open(job, self.finished())),
            _ => true,
        }
    }

    pub(super) fn show_tab(&mut self, tab: Tab) -> Task<Message> {
        let entity = self
            .tabs
            .iter()
            .find(|&e| self.tabs.data::<Tab>(e) == Some(&tab));
        match entity {
            Some(entity) => self.update(Message::Tab(entity)),
            None => Task::none(),
        }
    }

    fn finished(&self) -> bool {
        self.model.tab() == Tab::Finished
    }

    /// The job, when exactly one is selected.
    fn one_job(&self) -> Option<&Job> {
        match self.model.selection()[..] {
            [id] => self.model.job(id),
            _ => None,
        }
    }

    pub(super) fn can_preview(&self, job: &Job) -> bool {
        self.viewer.can_preview(job, self.finished())
    }

    /// What the viewer reports.
    fn viewed(&mut self, event: viewer::Event) -> Task<Message> {
        match event {
            viewer::Event::Slow(_) => {
                let task = self.say(fl!("document-getting"), None, GETTING_FOR);
                self.getting = Some(self.said);
                task
            }
            viewer::Event::Done(_) | viewer::Event::Canceled(_) => {
                // With a deletion on offer, the toast is also its Undo and keeps its own time.
                if self.getting.take() == Some(self.said) && self.model.notice().is_none() {
                    self.toasts = Toasts::new(Message::ToastClose);
                }
                Task::none()
            }
            viewer::Event::Failed(_, why) => {
                self.getting = None;
                self.say(why.words(), None, SAY_FOR)
            }
        }
    }

    /// The word for holding or releasing what is selected.
    pub(super) fn hold_words(&self) -> String {
        if self.selected_that(|c| c.hold).is_empty()
            && !self.selected_that(|c| c.release).is_empty()
        {
            fl!("release")
        } else {
            fl!("hold")
        }
    }

    /// Takes the dragged row's place from where the pointer is in the window.
    fn follow_drag(&mut self) {
        if let Some((bounds, scrolled)) = self.list_at {
            // Held inside the list, so that the row in the hand stays in sight.
            let half = rows::row_height() / 2.0;
            let inside = (self.cursor_y - bounds.y)
                .min(bounds.height - half)
                .max(half);
            self.pointer.y = inside + scrolled;
        }
    }

    /// Scrolls the row the keyboard is on into sight.
    fn show_cursor(&self) -> Task<Message> {
        let rows = &self.model.rows;
        let at = rows
            .iter()
            .position(|r| Some(r.job.id) == self.model.cursor);
        let (Some(at), Some((bounds, scrolled))) = (at, self.list_at) else {
            return Task::none();
        };
        let y = rows::into_view(at, scrolled, bounds.height);
        if y == 0.0 {
            return Task::none();
        }
        scroll_by(self.list_id.clone(), AbsoluteOffset { x: 0.0, y })
    }

    fn raise(&self) -> Task<Message> {
        match self.core.main_window_id() {
            Some(id) => cosmic::iced::window::gain_focus(id),
            None => Task::none(),
        }
    }

    fn move_jobs(&mut self, ids: &[i32], to: Move) -> Task<Message> {
        match self.model.move_jobs(ids, to) {
            Some(act) => self.ask(act),
            None => Task::none(),
        }
    }

    fn ask(&mut self, act: Act) -> Task<Message> {
        self.worker.ask(act);
        Task::none()
    }

    fn reply(&mut self, reply: Reply) -> Task<Message> {
        match reply {
            Reply::Usual(printers) => {
                self.model.set_usual(printers);
            }
            Reply::Update(Update::Now(snapshot)) => {
                if std::mem::take(&mut self.server_lost) {
                    cosmic_ext_log::info!("server-back", "The print server answers again");
                }
                self.model.update(snapshot);
                if self.model.wants_finished() {
                    self.worker.ask(Act::ReadFinished);
                }
                self.follow_drawer();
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
            }
            Reply::Finished(jobs) => {
                self.model.set_finished(jobs);
                self.follow_drawer();
            }
            Reply::NotDeleted(ids) => {
                self.model.not_deleted(&ids);
            }
            Reply::Failed(e, asked) => {
                self.model.refused();
                return self.say(words_for(&e, asked), None, SAY_FOR);
            }
        }
        Task::none()
    }

    fn delete(&mut self, ids: &[i32]) -> Task<Message> {
        let Some(act) = self.model.delete(ids) else {
            return Task::none();
        };
        self.worker.ask(act);
        self.offer_undo()
    }

    /// Says what was just done, with the way back.
    fn offer_undo(&mut self) -> Task<Message> {
        let Some(notice) = self.model.notice() else {
            return Task::none();
        };
        let (words, action) = match notice {
            Notice::Deleted(title) => (fl!("toast-deleted", title = title), fl!("undo")),
            Notice::Stopped(title) => (fl!("toast-stopped", title = title), fl!("start-over")),
            Notice::Several(count) => (fl!("toast-several", count = count), fl!("undo")),
            Notice::Moved { title, count, to } => (
                match title {
                    Some(title) => fl!("toast-moved", title = title, printer = to),
                    None => fl!("toast-several-moved", count = count, printer = to),
                },
                fl!("undo"),
            ),
        };
        self.say(words, Some(action), UNDO_FOR)
    }

    /// Takes down the toast there is, and puts up this one. While a deletion can still be
    /// taken back, whatever is said instead keeps offering that.
    pub(super) fn say(
        &mut self,
        words: String,
        action: Option<String>,
        stay: Duration,
    ) -> Task<Message> {
        let action = action.map(|words| (words, Box::new(Message::ToastUndo) as _));
        self.say_with(words, action, stay)
    }

    pub(super) fn say_with(
        &mut self,
        words: String,
        action: Option<(String, ToastAction)>,
        stay: Duration,
    ) -> Task<Message> {
        let undo = self.model.notice().is_some();
        let (action, stay) = match action {
            Some((words, message)) if undo && words == fl!("undo") => {
                (Some((words, message)), stay)
            }
            Some((words, message)) if undo && words == fl!("start-over") => {
                (Some((words, message)), stay)
            }
            _ if undo => (
                Some((fl!("undo"), Box::new(Message::ToastUndo) as _)),
                UNDO_FOR,
            ),
            action => (action, stay),
        };
        let action: Option<(String, ToastAction)> = action;
        self.toasts = Toasts::new(Message::ToastClose);
        self.said += 1;
        let mut toast = Toast::new(words).duration(stay);
        if let Some((words, message)) = action {
            toast = toast.action(words, message);
        }
        let said = self.said;
        self.toasts.push(toast).map(move |message| {
            cosmic::Action::App(match message {
                Message::ToastClose(id) => Message::ToastExpired(said, id),
                other => other,
            })
        })
    }

    pub(super) fn dismiss(&mut self, id: ToastId) {
        self.toasts.remove(id);
    }

    fn handle(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Reply(reply) => {
                let reply = reply.lock().ok().and_then(|mut r| r.take());
                match reply {
                    Some(reply) => self.reply(reply),
                    None => Task::none(),
                }
            }
            Message::Command(command) => self.command(command),
            Message::Key {
                key,
                modifiers,
                repeat,
                captured,
            } => self.key(key, modifiers, repeat, captured),
            Message::Printer(name) => {
                self.menu = None;
                self.drag = None;
                let left = self.leave_name();
                self.close_add();
                self.model.pick(&name);
                left
            }
            Message::Hold(id) => self.ask(Act::Hold(vec![id])),
            Message::Release(id) => self.ask(Act::Release(vec![id])),
            Message::Delete(id) => self.delete(&[id]),
            Message::PrintAgain(id) => {
                let act = self.model.print_again(id);
                self.ask(act)
            }
            Message::Tab(entity) => {
                self.tabs.activate(entity);
                let _ = self.leave_name();
                self.close_add();
                self.menu = None;
                self.drag = None;
                if let Some(&tab) = self.tabs.data::<Tab>(entity) {
                    self.model.show(tab);
                    if tab == Tab::Finished {
                        self.worker.ask(Act::ReadFinished);
                    }
                }
                Task::none()
            }
            Message::IconChoice(entity) => {
                self.icon_choice.activate(entity);
                if let Some(&icon) = self.icon_choice.data::<Icon>(entity) {
                    self.settings.icon = icon;
                    self.save_settings();
                }
                Task::none()
            }
            Message::SmallWindow(on) => {
                self.settings.small_window = on;
                self.save_settings();
                Task::none()
            }
            Message::Notify(on) => {
                self.settings.notify_finished = on;
                self.save_settings();
                Task::none()
            }
            Message::PrinterInfo => {
                self.toggle_drawer(Drawer::Printer);
                Task::none()
            }
            Message::CloseDrawer => {
                self.close_drawer();
                Task::none()
            }
            Message::Link(url) => {
                match std::process::Command::new("xdg-open").arg(url).spawn() {
                    Ok(mut child) => {
                        std::thread::spawn(move || child.wait());
                    }
                    Err(e) => cosmic_ext_log::error!(
                        "browser-failed",
                        "No browser was started: {}",
                        e.kind()
                    ),
                }
                Task::none()
            }
            Message::Pause => match self.model.printer() {
                Some(printer) => self.ask(Act::Pause(printer.name.clone())),
                None => Task::none(),
            },
            Message::Resume => match self.model.printer() {
                Some(printer) => self.ask(Act::Resume(printer.name.clone())),
                None => Task::none(),
            },
            Message::PrintTestPage => {
                let sent = self.say(fl!("test-page-sent"), None, SAY_FOR);
                let Some(name) = self.model.printer().map(|p| p.name.clone()) else {
                    return Task::none();
                };
                match self.model.test_page(&name, std::time::Instant::now()) {
                    Some(act) => {
                        self.worker.ask(act);
                        sent
                    }
                    None => Task::none(),
                }
            }
            Message::Setup(message) => self.setup_message(message),
            Message::AddToPanel => {
                launch::panel_settings();
                Task::none()
            }
            Message::LookAgain => self.ask(Act::Look),
            Message::Unfocused => {
                self.following.hold(false);
                Task::none()
            }
            Message::Focused => {
                self.following.hold(true);
                self.look_at_panel();
                Task::none()
            }
            Message::ToastUndo(id) => {
                self.toasts.remove(id);
                self.command(Command::Undo)
            }
            Message::ToastClose(id) => {
                self.toasts.remove(id);
                if let Some(act) = self.model.commit() {
                    self.worker.ask(act);
                }
                Task::none()
            }
            Message::ToastExpired(said, id) => {
                if said != self.said {
                    return Task::none();
                }
                self.handle(Message::ToastClose(id))
            }
            Message::Surface(action) => {
                self.menus.send(action);
                Task::none()
            }
            Message::Previewed(key, preview) => {
                self.pictures.read(key, &preview);
                if let Some(pages) = preview.pages {
                    let (id, created) = key;
                    self.worker.ask(Act::FilePages { id, created, pages });
                }
                Task::none()
            }
            Message::Peek(id) => {
                self.menu = None;
                self.model.click(id, false, false);
                self.command(Command::Preview)
            }
            Message::Viewer(event) => self.viewed(event),
            Message::Modifiers(modifiers) => {
                self.modifiers = modifiers;
                Task::none()
            }
            Message::RowPress(id) => {
                self.menu = None;
                let (ctrl, shift) = (self.modifiers.control(), self.modifiers.shift());
                // A press on one of several selected may begin dragging them all: the
                // selection shrinks to the one only when the button goes up without that.
                if ctrl || shift || !self.model.selected.contains(&id) {
                    self.model.click(id, ctrl, shift);
                }
                if !ctrl && !shift && self.model.movable().contains(&id) {
                    self.drag = Some(Drag {
                        id,
                        from: self.pointer,
                        active: false,
                    });
                } else if !ctrl && !shift {
                    self.model.click(id, false, false);
                }
                Task::none()
            }
            Message::Pointer(at) => {
                self.pointer = at;
                if let Some(drag) = &mut self.drag {
                    drag.active |= (at.y - drag.from.y).abs() > DRAG;
                }
                Task::none()
            }
            Message::OverList(over) => {
                self.over_list = over;
                Task::none()
            }
            Message::Moved(at) => {
                self.cursor_y = at.y;
                // Past the list it says nothing itself, and a drag goes on.
                if self.drag.as_ref().is_some_and(|d| d.active) {
                    self.follow_drag();
                }
                Task::none()
            }
            Message::Scrolled(view) => {
                self.list_at = Some((view.bounds(), view.absolute_offset().y));
                if self.drag.as_ref().is_some_and(|d| d.active) {
                    self.follow_drag();
                }
                Task::none()
            }
            Message::DragScroll => {
                let Some((bounds, _)) = self.list_at else {
                    return Task::none();
                };
                let y = rows::edge_scroll(self.cursor_y, bounds.y, bounds.y + bounds.height);
                if y == 0.0 {
                    return Task::none();
                }
                scroll_by(self.list_id.clone(), AbsoluteOffset { x: 0.0, y })
            }
            Message::Released => match self.drag.take() {
                Some(drag) if drag.active => {
                    let ids = self.dragged(drag.id);
                    let target = rows::row_at(self.pointer.y, self.model.rows.len());
                    let before = self.model.drop_before(&ids, target);
                    self.move_jobs(&ids, Move::Before(before))
                }
                Some(drag) => {
                    self.model.click(drag.id, false, false);
                    Task::none()
                }
                None => Task::none(),
            },
            Message::RowMenu(id) => {
                self.drag = None;
                if !self.model.selected.contains(&id) {
                    self.model.click(id, false, false);
                }
                self.model.cursor = Some(id);
                self.menu = self.model.job(id).map(|_| RowMenu {
                    at: self.pointer,
                    cursor: None,
                });
                Task::none()
            }
            Message::CloseMenu => {
                self.menu = None;
                Task::none()
            }
            Message::HoldSelected => {
                let ids = self.selected_that(|c| c.hold);
                self.ask(Act::Hold(ids))
            }
            Message::ReleaseSelected => {
                let ids = self.selected_that(|c| c.release);
                self.ask(Act::Release(ids))
            }
            Message::Quit => {
                let _ = self.leave_name();
                self.viewer.quit();
                self.worker.quit();
                cosmic::iced::exit()
            }
        }
    }

    fn command(&mut self, command: Command) -> Task<Message> {
        self.menu = None;
        let ids = self.model.selection();
        match command {
            Command::MoveTo(to) => {
                let acts = self.model.move_to(&ids, to);
                if acts.is_empty() {
                    return Task::none();
                }
                for act in acts {
                    self.worker.ask(act);
                }
                self.offer_undo()
            }
            Command::PrintNext => self.move_jobs(&ids, Move::Next),
            Command::MoveUp => self.move_jobs(&ids, Move::Up),
            Command::MoveDown => self.move_jobs(&ids, Move::Down),
            Command::HoldRelease => {
                let holdable = self.selected_that(|c| c.hold);
                let act = if holdable.is_empty() {
                    Act::Release(self.selected_that(|c| c.release))
                } else {
                    Act::Hold(holdable)
                };
                self.ask(act)
            }
            Command::Delete => self.delete(&ids),
            Command::PrintAgain => {
                for id in self.selected_that(|c| c.print_again) {
                    let act = self.model.print_again(id);
                    self.worker.ask(act);
                }
                Task::none()
            }
            Command::Preview | Command::Open => {
                if self.enabled(command)
                    && let Some(job) = self.one_job()
                {
                    if command == Command::Open {
                        self.viewer.open(job);
                    } else {
                        self.viewer.preview(job);
                    }
                }
                Task::none()
            }
            Command::SelectAll => {
                self.model.select_all();
                Task::none()
            }
            Command::Up
            | Command::Down
            | Command::ExtendUp
            | Command::ExtendDown
            | Command::First
            | Command::Last
            | Command::PageUp
            | Command::PageDown => {
                // A page is what is in sight less one row, which stays to read on from. A list
                // that has nothing to scroll is one page.
                let page = self.list_at.map_or(self.model.rows.len(), |(bounds, _)| {
                    ((bounds.height / rows::row_height()) as usize).saturating_sub(1)
                });
                let page = isize::try_from(page.max(2)).unwrap_or(isize::MAX);
                let by = match command {
                    Command::Up | Command::ExtendUp => -1,
                    Command::First => isize::MIN,
                    Command::Last => isize::MAX,
                    Command::PageUp => -page,
                    Command::PageDown => page,
                    _ => 1,
                };
                let extend = matches!(command, Command::ExtendUp | Command::ExtendDown);
                self.model.step(by, extend);
                self.show_cursor()
            }
            Command::Menu => {
                let at = self.model.cursor.and_then(|c| {
                    let row = self.model.rows.iter().position(|r| r.job.id == c)?;
                    Some(rows::menu_point(row))
                });
                self.menu = at.map(|at| RowMenu {
                    at,
                    cursor: Some(0),
                });
                Task::none()
            }
            Command::Undo => match self.model.undo() {
                Some(act) => {
                    // The offer is taken: its timer must not end a later one.
                    self.said += 1;
                    self.toasts = Toasts::new(Message::ToastClose);
                    self.ask(act)
                }
                None => Task::none(),
            },
            Command::PauseResume => {
                let Some(printer) = self.model.printer() else {
                    return Task::none();
                };
                let can = pressman_core::printer_controls(printer);
                if can.resume {
                    self.update(Message::Resume)
                } else if can.pause {
                    self.update(Message::Pause)
                } else {
                    Task::none()
                }
            }
            Command::NextPrinter => {
                let names: Vec<&str> = self.model.printers.iter().map(|p| &*p.name).collect();
                let now = self.model.printer().map(|p| p.name.as_str());
                let next = names
                    .iter()
                    .position(|&n| Some(n) == now)
                    .map(|at| names[(at + 1) % names.len()].to_owned());
                match next {
                    Some(name) => self.update(Message::Printer(name)),
                    None => Task::none(),
                }
            }
            Command::ShowQueue => self.show_tab(Tab::Queue),
            Command::ShowFinished => self.show_tab(Tab::Finished),
            Command::Quit => self.update(Message::Quit),
            Command::Info => {
                // The job the keyboard is on, else the printer.
                let drawer = self
                    .model
                    .cursor
                    .filter(|id| self.model.selected.contains(id))
                    .map_or(Drawer::Printer, Drawer::Job);
                self.toggle_drawer(drawer);
                Task::none()
            }
            Command::ShowSetup => self.show_tab(Tab::Setup),
            Command::AddPrinter => self.setup_message(SetupMessage::OpenAdd),
            Command::PrintEnvelope => {
                let printer = self.model.printer().map(|p| p.name.as_str());
                launch::envelope(printer, None);
                Task::none()
            }
            Command::Settings => {
                self.look_at_panel();
                self.toggle_drawer(Drawer::Settings);
                Task::none()
            }
            Command::Shortcuts => {
                self.toggle_drawer(Drawer::Shortcuts);
                Task::none()
            }
            Command::About => {
                self.toggle_drawer(Drawer::About);
                Task::none()
            }
        }
    }

    fn key(
        &mut self,
        key: Key,
        modifiers: Modifiers,
        repeat: bool,
        captured: bool,
    ) -> Task<Message> {
        if key == Key::Named(Named::Escape) {
            return self.escape(captured);
        }
        // The question before a removal has its own buttons.
        if self.setting.removal.is_some() {
            return Task::none();
        }
        if self.setting.choosing.is_some() {
            return match key {
                Key::Named(Named::ArrowDown) => self.choice_step(1),
                Key::Named(Named::ArrowUp) => self.choice_step(-1),
                _ => Task::none(),
            };
        }
        // What is typed into a field stays there.
        if captured && (self.setting.name.is_some() || self.adding_printers()) {
            return Task::none();
        }
        if self.menu.is_some() {
            return self.menu_key(&key);
        }
        // A focused button had it.
        let presses = key == Key::Named(Named::Enter)
            || matches!(&key, Key::Character(c) if c.as_str() == " ");
        if captured && presses {
            return Task::none();
        }
        match keys::pressed(&key, modifiers, repeat) {
            Some(command) => self.command(command),
            None => Task::none(),
        }
    }

    /// Up, Down and Enter in an open row menu.
    fn menu_key(&mut self, key: &Key) -> Task<Message> {
        let entries = view::menu_entries(self);
        let commands: Vec<Command> = entries.into_iter().flatten().collect();
        let on: Vec<bool> = commands.iter().map(|&c| self.enabled(c)).collect();
        let Some(menu) = &mut self.menu else {
            return Task::none();
        };
        match key {
            Key::Named(Named::ArrowDown) => menu.cursor = next_entry(&on, menu.cursor, 1),
            Key::Named(Named::ArrowUp) => menu.cursor = next_entry(&on, menu.cursor, -1),
            Key::Named(Named::Enter) => {
                if let Some(at) = menu.cursor.filter(|&at| on.get(at) == Some(&true)) {
                    return self.command(commands[at]);
                }
            }
            _ => {}
        }
        Task::none()
    }

    /// Closes what is on top: the menu, then the drawer, then the selection, then the window.
    fn escape(&mut self, captured: bool) -> Task<Message> {
        if self.menus.escape(captured) {
            return Task::none();
        }
        if self.menu.take().is_some() || self.drag.take().is_some() || self.escape_setup() {
            return Task::none();
        }
        if self.drawer.is_some() {
            self.close_drawer();
            return Task::none();
        }
        if !self.model.selected.is_empty() {
            self.model.clear_selection();
        }
        Task::none()
    }
}

/// The next entry that is on, from `at`, going around.
fn next_entry(on: &[bool], at: Option<usize>, by: isize) -> Option<usize> {
    let count = on.len() as isize;
    let from = at.map_or(if by > 0 { -1 } else { count }, |a| a as isize);
    (1..=count)
        .map(|n| (from + by * n).rem_euclid(count) as usize)
        .find(|&i| on[i])
}

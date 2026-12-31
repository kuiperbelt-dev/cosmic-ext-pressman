//! The "Print envelope" window: its own, with a process of its own.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use contacts_core::Directory;
use cosmic::app::{Core, Task};
use cosmic::iced::core::keyboard::{Key, Modifiers, key::Named};
use cosmic::iced::event::{self, Event};
use cosmic::iced::futures::channel::oneshot;
use cosmic::iced::widget::image::Handle;
use cosmic::iced::{Alignment, Length, Subscription, keyboard, window};
use cosmic::widget::text_editor::{self, Content};
use cosmic::widget::{self, button, column, row};
use cosmic::{Application, ApplicationExt, Element, theme};
use pressman_core::envelope::{self, Corner, End, Feed, Kind, Lie, Offer, Side, Sizes, Slot};
use pressman_core::words::{self, Trouble};
use pressman_core::{Bus, Client, JobState, Ticket, region};

use super::contacts;
use super::draw::{self, Fonts};
use super::memory::Memory;
use super::people::{self, Suggestion};
use super::{art, pdf};
use crate::following::{self, Following};
use crate::ui::{style, words_for};
use crate::worker::Asked;
use crate::{fl, format, launch};

/// The window's own id, so that it is a window of its own beside the queue's.
const APP_ID: &str = "dev.kuiperbelt.Pressman.Envelope";
const SHOW_PRINTER: &str = "show-printer";
const FIELDS: f32 = 300.0;
/// Below this width the preview stands over the fields.
const NARROW: f32 = 700.0;
/// The widest the preview is drawn.
const PREVIEW: f32 = 640.0;
const PAPER: [u8; 3] = [0xf7, 0xf5, 0xef];
/// How wide the list of contacts is beside the fields.
const CONTACTS: f32 = 340.0;
/// What the window keeps around a page, on the left and right together.
const FRAME: f32 = 16.0;
/// The height of the window's title bar.
const TITLE_BAR: f32 = 48.0;
/// The widest the picture of the printer is drawn, and the column of points beside it.
const SCENE: f32 = 480.0;
const POINTS: f32 = 340.0;
/// A press this soon after the page "Put the envelope in" opened was meant for the page before.
const UNREAD: Duration = Duration::from_millis(400);

pub struct Flags {
    pub client: Client,
    /// Where the app keeps its files.
    pub folder: PathBuf,
    pub printer: Option<String>,
}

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

/// What one printer offers for an envelope.
#[derive(Clone, Debug, Default)]
pub struct Offered {
    sizes: Sizes,
    /// Its word for the paper type of envelopes.
    paper_type: Option<String>,
    /// Its words for the places paper comes from, and the one it starts with.
    sources: Vec<String>,
    default_source: Option<String>,
    /// The paper it holds for ordinary printing.
    plain: String,
}

/// The queue name and the name shown of each printer, and the default one.
pub type Printers = (Vec<(String, String)>, Option<String>);

fn read_printers(client: &Client) -> Result<Printers, String> {
    let mut printers: Vec<(String, String)> = client
        .printers()
        .map_err(|e| words_for(&e, Asked::Other))?
        .into_iter()
        .map(|p| (p.name, p.title))
        .collect();
    printers.sort_by_key(|(name, title)| (title.to_lowercase(), name.clone()));
    let default = client.default_printer().ok().flatten();
    Ok((printers, default))
}

fn read_offered(client: &Client, queue: &str) -> Result<Offered, String> {
    let setup = client
        .setup(queue)
        .map_err(|e| words_for(&e, Asked::Other))?;
    let letter = region::paper() == Some(region::LETTER);
    let word = |offered: &[pressman_core::Offered], wanted: &[&str]| {
        wanted.iter().find_map(|wanted| {
            let has = |o: &&pressman_core::Offered| o.id.to_lowercase().contains(wanted);
            offered.iter().find(has).map(|o| o.id.clone())
        })
    };
    Ok(Offered {
        sizes: envelope::sizes(&setup.papers, letter),
        paper_type: word(&setup.paper_types, &["envelope"]),
        sources: setup.trays.iter().map(|t| t.id.clone()).collect(),
        default_source: setup.tray.clone(),
        plain: setup
            .paper
            .or_else(|| region::paper().map(str::to_owned))
            .unwrap_or_else(|| region::A4.to_owned()),
    })
}

/// Runs `work` off the window's thread.
fn off<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
    message: impl Fn(T) -> Message + Send + 'static,
) -> Task<Message> {
    let (send, receive) = oneshot::channel();
    std::thread::spawn(move || {
        let _ = send.send(work());
    });
    cosmic::iced::Task::future(receive).then(move |done| match done {
        Ok(done) => cosmic::iced::Task::done(cosmic::Action::App(message(done))),
        Err(_) => cosmic::iced::Task::none(),
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Page {
    Envelope,
    /// Asking where envelopes go in.
    Slot,
    /// Showing how to put the envelope in, before it is sent.
    Load,
    /// Asking for a marked sheet of paper.
    Mark,
    /// Asking what came out.
    Pick,
    /// The envelope is on its way to the printer.
    Sent,
    /// Asking how a wrong envelope came out.
    Wrong,
    /// A job is on its way through the printer.
    Printing,
}

/// How the job that is followed is doing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Doing {
    UnderWay,
    WantsPaper,
    Trouble(Trouble),
    Failed,
    Done,
}

/// The job that was sent last, until it is out of the printer.
struct Followed {
    job: i32,
    /// It is the test sheet, not the envelope.
    sheet: bool,
    doing: Doing,
    /// Since when the printer says that its paper is out.
    empty: Option<Instant>,
}

/// Between two looks at the job.
const LOOK: Duration = Duration::from_millis(700);
/// A feed that held one sheet is empty while that sheet prints. Longer than this it is not that.
const LAST_SHEET: Duration = Duration::from_secs(25);

/// The job's state and what the printer says, by the server.
type Look = Option<(JobState, Vec<String>)>;

fn look(client: &Client, queue: &str, job: i32) -> Look {
    std::thread::sleep(LOOK);
    let state = client.job(job).ok()?.state;
    let printers = client.printers().ok()?;
    let printer = printers.into_iter().find(|p| p.name == queue)?;
    Some((state, printer.reasons))
}

#[derive(Clone, Debug)]
pub enum Message {
    Fonts(LoadedFonts),
    Printers(Result<Printers, String>),
    Offered(String, Result<Offered, String>),
    /// The papers a queue's printer says it is set for.
    Loaded(String, Vec<String>),
    To(text_editor::Action),
    From(text_editor::Action),
    FromOn(bool),
    /// Something in the address books.
    People(people::Change),
    Suggestion(usize),
    OpenList,
    List(contacts::Message),
    Size(usize),
    Printer(usize),
    Print,
    Enter,
    /// The first test sheet is wanted.
    Test,
    OtherSlot,
    Slot(Slot),
    /// The envelope was sent, or why not.
    Printed(Result<i32, String>),
    PrintSheet,
    SheetPrinted(Result<i32, String>),
    /// What became of a job.
    Looked(i32, Look),
    TryAgain,
    /// The job is not wanted any more.
    GiveUp,
    Picked(Feed),
    Continue,
    Again,
    CameOutWrong,
    /// An envelope came out as it should.
    Right,
    /// One more envelope, to someone else.
    Another,
    Back,
    /// The keyboard moves on to the next control, or back to the one before.
    Focus(bool),
    Close,
    /// The window got the keyboard, or lost it.
    Focused(bool),
}

/// The fonts, in a message.
#[derive(Clone)]
pub struct LoadedFonts(Fonts);

impl std::fmt::Debug for LoadedFonts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Fonts")
    }
}

struct App {
    core: Core,
    client: Client,
    folder: PathBuf,
    memory: Memory,
    fonts: Option<Fonts>,
    printers: Vec<(String, String)>,
    /// The names in the printer list.
    printer_names: Vec<String>,
    printer: Option<usize>,
    /// The printers have been asked for and the answer has come.
    listed: bool,
    offered: Option<Offered>,
    /// The papers the printer says it is set for.
    loaded: Vec<String>,
    /// A test sheet is wanted, not an envelope.
    testing: bool,
    followed: Option<Followed>,
    size_names: Vec<String>,
    size: usize,
    to: Content,
    from: Content,
    to_id: widget::Id,
    /// The window has had the keyboard: the first time, it goes to the field To.
    entered: bool,
    from_id: widget::Id,
    /// The people of the address books, for the list under To.
    people: Directory,
    /// The two letters of the country envelopes are sent from.
    sender: Option<String>,
    suggestions: Vec<Suggestion>,
    /// The address books can be read.
    books: bool,
    /// The list under the "Contacts" button, while it is open.
    list: Option<contacts::List>,
    preview: Option<(Handle, f32, f32)>,
    too_long: bool,
    width: f32,
    height: f32,
    page: Page,
    /// Where "Where do envelopes go in?" was asked from.
    asked_from: Page,
    /// When the page "Put the envelope in" opened.
    opened: Instant,
    picked: Option<Feed>,
    /// A job is on its way to the server.
    sending: bool,
    /// Set while the envelope file cannot be saved.
    unsaved: bool,
    /// What the last thing done came to.
    said: Option<String>,
    /// Tells the applet that this window is in use.
    following: Following,
}

pub fn run(flags: Flags) -> cosmic::iced::Result {
    let settings = cosmic::app::Settings::default()
        .size(cosmic::iced::Size::new(920.0, 640.0))
        .size_limits(
            cosmic::iced::Limits::NONE
                .min_width(440.0)
                .min_height(420.0),
        );
    cosmic::app::run_single_instance::<App>(settings, flags)
}

fn size_words(kind: Kind) -> String {
    match kind {
        Kind::Number10 => fl!("envelope-size-number10"),
        Kind::A7 => fl!("envelope-size-a7"),
        Kind::A2 => fl!("envelope-size-a2"),
        Kind::Monarch => fl!("envelope-size-monarch"),
        Kind::Number6 => fl!("envelope-size-number6"),
        Kind::Dl => fl!("envelope-size-dl"),
        Kind::C5 => fl!("envelope-size-c5"),
        Kind::C6 => fl!("envelope-size-c6"),
        Kind::B5 => fl!("envelope-size-b5"),
    }
}

/// A field: a thin edge, and the accent color around the one with the keyboard.
fn field_style(t: &cosmic::Theme, status: text_editor::Status) -> text_editor::Style {
    let cosmic = t.cosmic();
    let accent = cosmic::iced::Color::from(cosmic.accent_color());
    let text = cosmic::iced::Color::from(cosmic.on_bg_color());
    let focused = matches!(status, text_editor::Status::Focused { .. });
    let mut selection = accent;
    selection.a = 0.4;
    text_editor::Style {
        background: cosmic::iced::Color::from(cosmic.bg_component_color()).into(),
        border: cosmic::iced::Border {
            radius: cosmic.corner_radii.radius_s.into(),
            width: if focused { 2.0 } else { 1.0 },
            color: if focused {
                accent
            } else {
                cosmic.bg_component_divider().into()
            },
        },
        placeholder: text,
        value: text,
        selection,
    }
}

/// An address holds no tabs: Tab leaves the field, and every other key does what it does.
fn tab_leaves(press: text_editor::KeyPress) -> Option<text_editor::Binding<Message>> {
    let focused = matches!(press.status, text_editor::Status::Focused { .. });
    if focused && press.key == Key::Named(Named::Tab) && !press.modifiers.control() {
        return Some(text_editor::Binding::Custom(Message::Focus(
            press.modifiers.shift(),
        )));
    }
    text_editor::Binding::from_key_press(press)
}

/// A field under its name.
fn labeled<'a>(
    label: String,
    field: Element<'a, Message>,
) -> widget::Column<'a, Message, cosmic::Theme> {
    column::with_capacity(2)
        .push(widget::text::heading(label))
        .push(field)
        .spacing(theme::spacing().space_xxxs)
}

/// The line that names To or From, with the control at its end.
fn head<'a>(
    words: String,
    control: Element<'a, Message>,
) -> widget::Row<'a, Message, cosmic::Theme> {
    row::with_capacity(2)
        .push(widget::text::heading(words).width(Length::Fill))
        .push(control)
        .align_y(Alignment::Center)
}

fn accent() -> String {
    hex(theme::active().cosmic().accent_color().into())
}

fn hex(c: cosmic::iced::Color) -> String {
    let byte = |v: f32| (v * 255.0).round() as u8;
    format!("#{:02x}{:02x}{:02x}", byte(c.r), byte(c.g), byte(c.b))
}

fn where_words(slot: Slot) -> String {
    match slot {
        Slot::Rear => fl!("envelope-where-rear"),
        Slot::Front => fl!("envelope-where-front"),
        Slot::Tray => fl!("envelope-where-tray"),
    }
}

fn on_accent() -> String {
    hex(theme::active().cosmic().on_accent_color().into())
}

fn picture<'a>(svg: Vec<u8>) -> Element<'a, Message> {
    widget::svg(widget::svg::Handle::from_memory(svg))
        .width(Length::Fixed(art::HELD.0))
        .height(Length::Fixed(art::HELD.1))
        .into()
}

impl App {
    fn queue(&self) -> Option<&str> {
        let (name, _) = self.printers.get(self.printer?)?;
        Some(name)
    }

    fn offer(&self) -> Option<&Offer> {
        self.offered.as_ref()?.sizes.offers.get(self.size)
    }

    /// The source an envelope job asks for when nobody has said where envelopes go in.
    fn job_source(&self) -> Option<String> {
        let offered = self.offered.as_ref()?;
        envelope::job_source(&offered.sources, offered.default_source.as_deref())
    }

    /// Where envelopes go into the printer: as the person said, else as the printer tells.
    fn slot(&self) -> Option<Slot> {
        match self.memory.slots.get(self.queue()?) {
            Some(&chosen) => Some(chosen.into()),
            None => Slot::of(&self.job_source()?),
        }
    }

    /// The source to ask the printer for.
    fn source(&self) -> Option<String> {
        let job = self.job_source();
        match self.slot() {
            Some(slot) if job.as_deref().and_then(Slot::of) != Some(slot) => {
                slot.source(&self.offered.as_ref()?.sources).cloned()
            }
            _ => job,
        }
    }

    fn learned(&self) -> Option<Feed> {
        self.memory.slot_feed(self.queue()?, self.slot()?)
    }

    /// How the printer prints, as learned or else as most do.
    fn feed(&self) -> Option<Feed> {
        self.learned().or_else(|| self.slot().map(Feed::usual))
    }

    fn open_mark(&mut self) {
        self.testing = true;
        self.page = Page::Mark;
        self.said = None;
    }

    fn settle_slot(&mut self) {
        if let (Some(queue), Some(slot)) = (self.queue().map(str::to_owned), self.slot())
            && self.memory.use_slot(&queue, slot)
        {
            self.save();
        }
    }

    fn open_load(&mut self) {
        self.testing = false;
        self.page = Page::Load;
        self.opened = Instant::now();
        self.said = None;
    }

    /// The page that follows once the slot is known, or something about it was learned.
    fn go_on(&mut self) -> Task<Message> {
        self.said = None;
        if self.can_print() {
            self.open_load();
        } else {
            self.page = Page::Envelope;
        }
        self.ask_loaded()
    }

    fn follow(&mut self, job: i32, sheet: bool) -> Task<Message> {
        self.followed = Some(Followed {
            job,
            sheet,
            doing: Doing::UnderWay,
            empty: None,
        });
        self.page = Page::Printing;
        self.said = None;
        self.look()
    }

    fn look(&self) -> Task<Message> {
        let (Some(followed), Some(queue)) = (&self.followed, self.queue().map(str::to_owned))
        else {
            return Task::none();
        };
        let (client, job) = (self.client.clone(), followed.job);
        off(
            move || look(&client, &queue, job),
            move |look| Message::Looked(job, look),
        )
    }

    fn looked(&mut self, look: Look) -> Task<Message> {
        let Some(followed) = &mut self.followed else {
            return Task::none();
        };
        // A server that does not answer now may do so at the next look.
        if let Some((state, reasons)) = look {
            let trouble = words::trouble(&reasons);
            if trouble != Some(Trouble::OutOfPaper) {
                followed.empty = None;
            }
            let needed = reasons.iter().any(|r| r.starts_with("media-needed"));
            followed.doing = match (state, trouble) {
                (JobState::Completed, _) => Doing::Done,
                (JobState::Pending | JobState::Processing, Some(Trouble::OutOfPaper)) => {
                    let since = *followed.empty.get_or_insert_with(Instant::now);
                    if needed || since.elapsed() >= LAST_SHEET {
                        Doing::WantsPaper
                    } else {
                        Doing::UnderWay
                    }
                }
                (JobState::Pending | JobState::Processing, Some(other)) => Doing::Trouble(other),
                (JobState::Pending | JobState::Processing, None) => Doing::UnderWay,
                _ => Doing::Failed,
            };
        }
        match followed.doing {
            Doing::Done => {
                self.page = if followed.sheet {
                    Page::Pick
                } else {
                    Page::Sent
                };
                self.picked = None;
                self.opened = Instant::now();
                self.followed = None;
                Task::none()
            }
            _ => self.look(),
        }
    }

    /// Asks the printer which paper it is set for.
    fn ask_loaded(&self) -> Task<Message> {
        let Some(queue) = self.queue().map(str::to_owned) else {
            return Task::none();
        };
        let client = self.client.clone();
        let asked = queue.clone();
        off(
            move || pressman_core::loaded(&client, &Bus::System, &asked),
            move |loaded| Message::Loaded(queue.clone(), loaded),
        )
    }

    /// That the printer is set for another paper than the envelope, and may stop to ask.
    fn other_paper(&self) -> Option<Element<'_, Message>> {
        let ours = envelope::paper_size(&self.offer()?.media)?;
        let same = |media: &String| {
            envelope::paper_size(media)
                .is_some_and(|(w, h)| (w - ours.0).abs() < 4.0 && (h - ours.1).abs() < 4.0)
        };
        if self.loaded.is_empty() || self.loaded.iter().any(same) {
            return None;
        }
        let papers: Vec<String> = self.loaded.iter().map(|m| format::paper(m)).collect();
        let words = fl!("envelope-other-paper", papers = papers.join(", "));
        Some(style::body(words, style::muted).into())
    }

    fn save(&mut self) {
        // Saved at every edit, so a failure that lasts is logged once.
        match self.memory.save(&self.folder) {
            Ok(()) => {
                if std::mem::take(&mut self.unsaved) {
                    cosmic_ext_log::info!("saved-again", "The envelope file is saved again");
                }
            }
            Err(e) => {
                if !std::mem::replace(&mut self.unsaved, true) {
                    cosmic_ext_log::error!(
                        "save-failed",
                        "The envelope file was not saved: {}",
                        e.kind()
                    );
                }
            }
        }
    }

    /// The size drawn: the one picked, else the region's usual one.
    fn kind(&self) -> Kind {
        self.offer().map_or_else(
            || {
                if region::paper() == Some(region::LETTER) {
                    Kind::Number10
                } else {
                    Kind::Dl
                }
            },
            |o| o.kind,
        )
    }

    fn layout(&self, to: &str) -> Option<envelope::Layout> {
        let fonts = self.fonts.as_ref()?;
        let from = if self.memory.from_on {
            self.memory.from.as_str()
        } else {
            ""
        };
        let measure = |text: &str, size| fonts.width(text, size);
        Some(envelope::layout(self.kind().size(), from, to, &measure))
    }

    fn preview_width(&self) -> f32 {
        let sp = theme::spacing();
        let room = if self.width < NARROW {
            self.width - f32::from(2 * sp.space_m)
        } else {
            let edges = 2 * sp.space_m + sp.space_s + sp.space_xxxs;
            self.width - FIELDS - f32::from(edges)
        };
        // Drawn to the scale of a #10 envelope, so that smaller ones look smaller.
        let (long, _) = self.kind().size();
        (room.min(PREVIEW) * (long / Kind::Number10.size().0).min(1.0)).max(200.0)
    }

    fn redraw(&mut self) {
        let Some(layout) = self.layout(&self.memory.to) else {
            return;
        };
        let Some(fonts) = &self.fonts else { return };
        self.too_long = layout.too_long;
        let mut shapes = fonts.addresses(&layout);
        shapes.extend(fonts.stamp(layout.width, &fl!("envelope-stamp")));
        let width = self.preview_width();
        let scale = width / layout.width;
        let size = (layout.width, layout.height);
        // Twice as fine as shown, for screens that scale.
        self.preview = draw::raster(&shapes, size, scale * 2.0, PAPER)
            .map(|(w, h, rgba)| (Handle::from_rgba(w, h, rgba), width, layout.height * scale));
    }

    fn suggest(&mut self) {
        let typed = self.to.text();
        self.suggestions = people::suggestions(
            &self.memory.suggestions(&typed),
            &self.people,
            &typed,
            self.sender.as_deref(),
        );
    }

    /// Puts an address picked from a list into To.
    fn fill(&mut self, address: String) {
        self.to = Content::with_text(&address);
        self.memory.to = address;
        self.said = None;
        self.save();
    }

    /// How far below the top of the page the list of contacts starts.
    fn list_top(&self) -> f32 {
        let sp = theme::spacing();
        if self.width < NARROW {
            f32::from(sp.space_xs)
        } else {
            // Under the line that names To.
            f32::from(sp.space_xs + sp.space_xxxs + sp.space_l)
        }
    }

    /// The height the list of contacts can take up, inside its own edges.
    fn list_room(&self) -> f32 {
        let edges = f32::from(theme::spacing().space_xs) * 3.0;
        self.height - TITLE_BAR - self.list_top() - edges
    }

    fn list_message(&mut self, message: contacts::Message) -> Task<Message> {
        use contacts::Message as In;
        let room = self.list_room();
        let Some(list) = &mut self.list else {
            return Task::none();
        };
        match message {
            In::Query(query) => {
                return list.search(query, &self.people, self.sender.as_deref(), room);
            }
            In::Scrolled(to) => list.scrolled(to),
            In::Step(by, page) => return list.step(by, page),
            In::Pick(_) | In::Enter => {
                let at = match message {
                    In::Pick(at) => Some(at),
                    _ => None,
                };
                if let Some(address) = list.picked(at).map(|s| s.address.clone()) {
                    self.list = None;
                    self.fill(address);
                    self.suggest();
                    self.redraw();
                }
            }
            In::OpenContacts => {
                if let Some(words) = list.contacts() {
                    launch::contacts(words);
                }
                self.list = None;
            }
            In::Close => self.list = None,
        }
        Task::none()
    }

    /// The list of contacts over the page. A click beside it closes it.
    fn over<'a>(&'a self, page: Element<'a, Message>) -> Element<'a, Message> {
        let mut layers = cosmic::iced::widget::Stack::with_capacity(3).push(page);
        if let Some(list) = self.list.as_ref().filter(|_| self.page == Page::Envelope) {
            let sp = theme::spacing();
            let left = f32::from(sp.space_m);
            let width = if self.width < NARROW {
                self.width - 2.0 * left
            } else {
                CONTACTS
            };
            let outside = widget::mouse_area(
                widget::Space::new()
                    .width(Length::Fill)
                    .height(Length::Fill),
            )
            .on_press(Message::List(contacts::Message::Close));
            let list = cosmic::iced::widget::opaque(list.view(width).map(Message::List));
            layers = layers.push(cosmic::iced::widget::opaque(outside)).push(
                widget::container(list).padding(cosmic::iced::Padding {
                    top: self.list_top(),
                    left,
                    ..cosmic::iced::Padding::ZERO
                }),
            );
        }
        layers.into()
    }

    fn pick_printer(&mut self, at: usize) -> Task<Message> {
        self.printer = Some(at);
        self.page = Page::Envelope;
        self.offered = None;
        self.loaded.clear();
        self.size_names.clear();
        self.said = None;
        let Some(queue) = self.queue().map(str::to_owned) else {
            return Task::none();
        };
        let client = self.client.clone();
        let asked = queue.clone();
        off(
            move || read_offered(&client, &asked),
            move |offered| Message::Offered(queue.clone(), offered),
        )
    }

    fn can_print(&self) -> bool {
        !self.sending
            && self.fonts.is_some()
            && self.offer().is_some()
            && !self.memory.to.trim().is_empty()
            && !self.too_long
    }

    fn send(
        &mut self,
        title: String,
        document: Vec<u8>,
        ticket: Ticket,
        done: fn(Result<i32, String>) -> Message,
    ) -> Task<Message> {
        let Some(queue) = self.queue().map(str::to_owned) else {
            return Task::none();
        };
        self.sending = true;
        self.said = None;
        let client = self.client.clone();
        off(
            move || {
                client
                    .print_exact(&queue, &title, &document, &ticket)
                    .map_err(|e| words_for(&e, Asked::Other))
            },
            done,
        )
    }

    /// "Print" in the window: on to whatever is still to be told, else how the envelope goes in.
    fn print(&mut self) -> Task<Message> {
        if !self.can_print() {
            return Task::none();
        }
        if self.slot().is_none() {
            self.testing = false;
            self.asked_from = Page::Envelope;
            self.page = Page::Slot;
            self.said = None;
        } else {
            return self.go_on();
        }
        Task::none()
    }

    /// Sends the envelope, once how it goes in has been shown.
    fn print_envelope(&mut self) -> Task<Message> {
        if !self.can_print() {
            return Task::none();
        }
        let (Some(feed), Some(layout), Some(fonts), Some(offer), Some(offered)) = (
            self.feed(),
            self.layout(&self.memory.to),
            &self.fonts,
            self.offer(),
            &self.offered,
        ) else {
            return Task::none();
        };
        let size = (layout.width, layout.height);
        let turned = draw::placed(fonts.addresses(&layout), feed.turn().matrix(size));
        let document = pdf::page((size.1, size.0), &turned);
        let ticket = Ticket {
            media: offer.media.clone(),
            paper_type: offered.paper_type.clone(),
            tray: self.source(),
            color: false,
        };
        self.send(fl!("envelope-job"), document, ticket, Message::Printed)
    }

    fn print_sheet(&mut self) -> Task<Message> {
        let sample = |typed: &str, word: String| {
            if typed.trim().is_empty() {
                format!("{word}\n{word}")
            } else {
                typed.to_owned()
            }
        };
        let (Some(fonts), Some(offered)) = (&self.fonts, &self.offered) else {
            return Task::none();
        };
        let Some((short, long)) = envelope::paper_size(&offered.plain) else {
            return Task::none();
        };
        let measure = |text: &str, size| fonts.width(text, size);
        let layout = envelope::layout(
            self.kind().size(),
            &sample(&self.memory.from, fl!("envelope-from")),
            &sample(&self.memory.to, fl!("envelope-to")),
            &measure,
        );
        let shapes = draw::test_sheet(fonts, &layout, (short, long));
        let ticket = Ticket {
            media: offered.plain.clone(),
            paper_type: None,
            tray: self.source(),
            color: false,
        };
        let document = pdf::page((short, long), &shapes);
        self.send(
            fl!("envelope-test-job"),
            document,
            ticket,
            Message::SheetPrinted,
        )
    }

    fn field<'a>(
        &self,
        id: &widget::Id,
        content: &'a Content,
        message: fn(text_editor::Action) -> Message,
    ) -> Element<'a, Message> {
        widget::text_editor::TextEditor::new(content)
            .id(id.clone())
            .on_action(message)
            // Three lines and the padding around them.
            .min_height(60.0 + f32::from(2 * theme::spacing().space_xxs))
            .padding([theme::spacing().space_xxs, theme::spacing().space_xs])
            .style(field_style)
            .key_binding(tab_leaves)
            .into()
    }

    fn fields(&self) -> Element<'_, Message> {
        let sp = theme::spacing();
        let choose: Element<'_, Message> = if self.books {
            button::standard(fl!("envelope-contacts"))
                .leading_icon(widget::icon::from_name("system-users-symbolic").size(16))
                .tooltip(fl!("envelope-contacts-tip"))
                .on_press(Message::OpenList)
                .into()
        } else {
            widget::Space::new().into()
        };
        // As high as the button at its end, which the list of contacts starts under.
        let to_head = head(fl!("envelope-to"), choose).height(Length::Fixed(f32::from(sp.space_l)));
        let mut to = column::with_capacity(3)
            .push(to_head)
            .push(self.field(&self.to_id, &self.to, Message::To))
            .spacing(sp.space_xxxs);
        if !self.suggestions.is_empty() {
            let mut list = column::with_capacity(self.suggestions.len());
            for (i, suggestion) in self.suggestions.iter().enumerate() {
                list = list.push(contacts::line(
                    suggestion,
                    false,
                    Length::Shrink,
                    Message::Suggestion(i),
                ));
            }
            to = to.push(style::card(list).padding(sp.space_xxxs));
        }
        let on = widget::toggler(self.memory.from_on)
            .on_toggle(Message::FromOn)
            .label(None::<String>);
        let mut from = column::with_capacity(2)
            .push(head(fl!("envelope-from"), on.into()))
            .spacing(sp.space_xxxs);
        if self.memory.from_on {
            from = from.push(self.field(&self.from_id, &self.from, Message::From));
        }
        let mut fields = column::with_capacity(6)
            .push(to)
            .push(from)
            // No wider than at standard density, so that the window holds every field.
            .spacing(sp.space_s.min(16));
        if !self.size_names.is_empty() {
            let size = widget::dropdown(&self.size_names, Some(self.size), Message::Size)
                .width(Length::Fill);
            fields = fields.push(labeled(fl!("envelope-size"), size.into()));
        }
        if !self.printer_names.is_empty() {
            let printer = widget::dropdown(&self.printer_names, self.printer, Message::Printer)
                .width(Length::Fill);
            fields = fields.push(labeled(fl!("envelope-printer"), printer.into()));
        }
        fields.into()
    }

    /// What is wrong with the printer or the address, in one line.
    fn note(&self) -> Option<String> {
        if self.listed && self.printers.is_empty() {
            return Some(fl!("envelope-no-printers"));
        }
        if let (Some(offered), Some((_, name))) = (
            &self.offered,
            self.printer.and_then(|at| self.printers.get(at)),
        ) {
            if offered.sizes.offers.is_empty() {
                return Some(fl!("envelope-none-listed", printer = name.as_str()));
            }
            if offered.sizes.custom {
                return Some(fl!("envelope-custom-size", printer = name.as_str()));
            }
        }
        self.too_long.then(|| fl!("envelope-too-long"))
    }

    /// Under the preview: that a test sheet comes first, or the slot that is in use.
    fn how(&self) -> Option<Element<'_, Message>> {
        self.offer()?;
        let sp = theme::spacing();
        let learned = self.slot().filter(|_| self.learned().is_some());
        Some(match learned {
            Some(slot) => row::with_capacity(2)
                .push(
                    widget::container(style::body(where_words(slot), style::muted))
                        .width(Length::Fill),
                )
                .push(button::standard(fl!("envelope-wrong")).on_press(Message::CameOutWrong))
                .spacing(sp.space_s)
                .align_y(Alignment::Center)
                .into(),
            None => {
                let content = row::with_capacity(2)
                    .push(widget::text::heading(fl!("envelope-untried")).width(Length::Fill))
                    .push(button::standard(fl!("envelope-test")).on_press(Message::Test))
                    .spacing(sp.space_s)
                    .align_y(Alignment::Center);
                style::card(content)
                    .padding([sp.space_xs, sp.space_s])
                    .width(Length::Fill)
                    .into()
            }
        })
    }

    /// The picture of the envelope.
    fn printed(&self) -> Option<Element<'_, Message>> {
        let (handle, w, h) = self.preview.as_ref()?;
        let picture = widget::image(handle.clone())
            .width(Length::Fixed(*w))
            .height(Length::Fixed(*h));
        Some(picture.into())
    }

    fn shown(&self) -> Element<'_, Message> {
        let sp = theme::spacing();
        let mut shown = column::with_capacity(3).spacing(sp.space_s);
        let mut width = PREVIEW.min(self.width - f32::from(2 * sp.space_m));
        if let Some((_, w, _)) = &self.preview {
            shown = shown.push_maybe(self.printed());
            width = width.max(*w);
        }
        if let Some(note) = self.note() {
            shown = shown.push(style::body(note, style::warning));
        }
        // Where there is room it stands under the picture; a narrow window shows the fields first.
        if let Some(how) = self.how().filter(|_| self.width >= NARROW) {
            shown = shown.push(how);
        }
        shown.max_width(width).into()
    }

    fn footer<'a>(
        &self,
        first: Option<Element<'a, Message>>,
        buttons: Vec<Element<'a, Message>>,
        left: Option<String>,
    ) -> Element<'a, Message> {
        let sp = theme::spacing();
        let mut footer = row::with_capacity(buttons.len() + 2)
            .spacing(sp.space_xxs)
            .align_y(Alignment::Center)
            .push_maybe(first);
        let left = left.unwrap_or_default();
        footer = footer.push(
            widget::container(style::line(style::body(left, style::muted))).width(Length::Fill),
        );
        for button in buttons {
            footer = footer.push(button);
        }
        widget::container(footer)
            .padding([sp.space_xs, sp.space_m, sp.space_m, sp.space_m])
            .into()
    }

    fn envelope_page(&self) -> Element<'_, Message> {
        let sp = theme::spacing();
        let body: Element<'_, Message> = if self.width < NARROW {
            widget::scrollable(
                column::with_capacity(3)
                    .push(self.shown())
                    .push(self.fields())
                    .push_maybe(self.how())
                    .spacing(sp.space_m)
                    .padding([sp.space_xs, sp.space_m]),
            )
            .height(Length::Fill)
            .into()
        } else {
            row::with_capacity(2)
                .push(
                    widget::scrollable(widget::container(self.fields()).padding([
                        0,
                        sp.space_xxs,
                        0,
                        0,
                    ]))
                    .width(Length::Fixed(FIELDS))
                    .height(Length::Fill),
                )
                .push(widget::scrollable(self.shown()).height(Length::Fill))
                .spacing(sp.space_s)
                .padding([sp.space_xs, sp.space_m, 0, sp.space_m])
                .height(Length::Fill)
                .into()
        };
        let mut print = button::suggested(fl!("envelope-print"));
        if self.can_print() {
            print = print.on_press(Message::Print);
        }
        let buttons = vec![
            button::standard(fl!("envelope-cancel"))
                .on_press(Message::Close)
                .into(),
            print.into(),
        ];
        column::with_capacity(2)
            .push(body)
            .push(self.footer(None, buttons, self.said.clone()))
            .into()
    }

    fn printer_title(&self) -> &str {
        self.printer
            .and_then(|at| self.printers.get(at))
            .map_or("", |(_, name)| name.as_str())
    }

    /// The width of the picture of the printer.
    fn scene_width(&self) -> f32 {
        let sp = theme::spacing();
        let edges = FRAME + 2.0 * f32::from(sp.space_l);
        if self.width < NARROW {
            (self.width - edges).min(SCENE)
        } else {
            // Low enough to need no scrolling.
            let (w, h) = art::SCENE;
            // The page without the picture: title bar, heading, footer and edges.
            let around = TITLE_BAR + f32::from(sp.space_l + sp.space_xs + sp.space_m) + 104.0;
            (self.width - edges - f32::from(sp.space_l) - POINTS)
                .min(SCENE)
                .min(((self.height - around) * w / h).max(SCENE / 2.0))
        }
    }

    fn scene<'a>(
        slot: Slot,
        sheet: art::Sheet,
        width: f32,
        numbered: bool,
    ) -> Element<'a, Message> {
        let (accent, on_accent) = (accent(), on_accent());
        let points = numbered.then_some((accent.as_str(), on_accent.as_str()));
        let (w, h) = art::SCENE;
        widget::svg(widget::svg::Handle::from_memory(art::printer(
            slot, sheet, &accent, points,
        )))
        .width(Length::Fixed(width))
        .height(Length::Fixed(width * h / w))
        .into()
    }

    /// One numbered point: what to see to, and a line about it.
    fn point<'a>(number: u8, head: Element<'a, Message>, line: String) -> Element<'a, Message> {
        let sp = theme::spacing();
        let number = widget::container(widget::text::heading(number.to_string()))
            .center_x(Length::Fixed(26.0))
            .center_y(Length::Fixed(26.0))
            .class(theme::Container::custom(|t| {
                let cosmic = t.cosmic();
                widget::container::Style {
                    text_color: Some(cosmic.on_accent_color().into()),
                    background: Some(cosmic::iced::Color::from(cosmic.accent_color()).into()),
                    border: cosmic::iced::Border {
                        radius: 13.0.into(),
                        ..Default::default()
                    },
                    ..Default::default()
                }
            }));
        let words = column::with_capacity(2)
            .push(head)
            .push(style::body(line, style::muted))
            .spacing(sp.space_xxxs)
            .width(Length::Fill);
        row::with_capacity(2)
            .push(number)
            .push(words)
            .spacing(sp.space_s)
            .into()
    }

    fn points<'a>(lie: Lie, slot: Slot) -> Element<'a, Message> {
        let upright = slot == Slot::Rear;
        let side = match (lie.front, upright) {
            (true, true) => fl!("envelope-front-facing"),
            (true, false) => fl!("envelope-front-up"),
            (false, true) => fl!("envelope-flap-facing"),
            (false, false) => fl!("envelope-flap-up"),
        };
        let stamp = match lie.stamp {
            Corner::BottomRight => fl!("envelope-stamp-bottom-right"),
            Corner::BottomLeft => fl!("envelope-stamp-bottom-left"),
            Corner::TopLeft => fl!("envelope-stamp-far-left"),
            Corner::TopRight => fl!("envelope-stamp-far-right"),
        };
        let left = matches!(lie.stamp, Corner::TopLeft | Corner::BottomLeft);
        let (flap, about) = match (lie.front, left) {
            (true, false) => (fl!("envelope-flap-right"), fl!("envelope-flap-unseen")),
            (true, true) => (fl!("envelope-flap-left"), fl!("envelope-flap-unseen")),
            (false, false) => (fl!("envelope-flap-closed"), fl!("envelope-fold-right")),
            (false, true) => (fl!("envelope-flap-closed"), fl!("envelope-fold-left")),
        };
        column::with_capacity(3)
            .push(Self::point(1, widget::text::title2(side).into(), stamp))
            .push(Self::point(2, widget::text::title4(flap).into(), about))
            .push(Self::point(
                3,
                widget::text::title4(fl!("envelope-guides")).into(),
                fl!("envelope-one"),
            ))
            .spacing(theme::spacing().space_l)
            .into()
    }

    fn other_slot<'a>() -> Element<'a, Message> {
        button::standard(fl!("envelope-other-slot"))
            .on_press(Message::OtherSlot)
            .into()
    }

    fn load_page(&self) -> Element<'_, Message> {
        let sp = theme::spacing();
        let (Some(slot), Some(feed)) = (self.slot(), self.feed()) else {
            return self.envelope_page();
        };
        let lie = envelope::lie(slot, feed.side);
        let width = self.scene_width();
        let picture = style::card(Self::scene(
            slot,
            art::Sheet::Envelope(lie),
            width - 2.0 * f32::from(sp.space_xs),
            true,
        ))
        .padding(sp.space_xs);
        let title = column::with_capacity(3)
            .push(widget::text::title3(fl!("envelope-put")))
            .push(style::body(
                format!("{} \u{b7} {}", self.printer_title(), where_words(slot)),
                style::muted,
            ))
            .push_maybe(self.other_paper());
        let wrong = if self.learned().is_some() {
            button::standard(fl!("envelope-wrong")).on_press(Message::CameOutWrong)
        } else {
            button::standard(fl!("envelope-test-first")).on_press(Message::Test)
        };
        let mut print = button::suggested(fl!("envelope-print"));
        if self.can_print() {
            print = print.on_press(Message::Print);
        }
        let buttons = vec![
            button::standard(fl!("envelope-back"))
                .on_press(Message::Back)
                .into(),
            print.into(),
        ];
        let narrow = self.width < NARROW;
        let (body, first): (Element<'_, Message>, Option<Element<'_, Message>>) = if narrow {
            let more = row::with_capacity(2)
                .push(Self::other_slot())
                .push(wrong)
                .spacing(sp.space_xxs)
                .wrap();
            let body = column::with_capacity(4)
                .push(title)
                .push(picture)
                .push(Self::points(lie, slot))
                .push(more)
                .spacing(sp.space_m);
            (body.into(), None)
        } else {
            let points = column::with_capacity(2)
                .push(Self::points(lie, slot))
                .push(Self::other_slot())
                // No wider than at standard density, so that the page holds them all.
                .spacing(sp.space_l.min(32))
                .padding([sp.space_l.min(32), 0, 0, 0])
                .width(Length::Fixed(POINTS));
            let body = column::with_capacity(2)
                .push(title)
                .push(
                    row::with_capacity(2)
                        .push(picture)
                        .push(points)
                        .spacing(sp.space_l),
                )
                .spacing(sp.space_s);
            (body.into(), Some(wrong.into()))
        };
        column::with_capacity(2)
            .push(
                widget::scrollable(
                    widget::container(body)
                        .padding([sp.space_xs, sp.space_l])
                        .width(Length::Fill),
                )
                .height(Length::Fill),
            )
            .push(self.footer(first, buttons, self.said.clone()))
            .into()
    }

    fn slot_card<'a>(slot: Slot, width: f32) -> Element<'a, Message> {
        let sp = theme::spacing();
        let label = match slot {
            Slot::Rear => fl!("envelope-ask-rear"),
            Slot::Front => fl!("envelope-ask-front"),
            Slot::Tray => fl!("envelope-ask-tray"),
        };
        let content = column::with_capacity(2)
            .push(Self::scene(
                slot,
                art::Sheet::Blank,
                width - 2.0 * f32::from(sp.space_xs),
                false,
            ))
            .push(widget::text::heading(label).center().width(Length::Fill))
            .spacing(sp.space_s)
            .align_x(Alignment::Center);
        button::custom(style::card(content).padding(sp.space_xs))
            .class(theme::Button::MenuItem)
            .padding(0)
            .width(Length::Fixed(width))
            .on_press(Message::Slot(slot))
            .into()
    }

    fn slot_page(&self) -> Element<'_, Message> {
        let sp = theme::spacing();
        let slots = [Slot::Rear, Slot::Front, Slot::Tray];
        let room = self.width - FRAME - 2.0 * f32::from(sp.space_l);
        let cards: Element<'_, Message> = if self.width < NARROW {
            let width = room.min(320.0);
            let mut cards = column::with_capacity(3).spacing(sp.space_s);
            for slot in slots {
                cards = cards.push(Self::slot_card(slot, width));
            }
            cards.into()
        } else {
            let width = ((room - 2.0 * f32::from(sp.space_m)) / 3.0).min(270.0);
            let mut cards = row::with_capacity(3).spacing(sp.space_m);
            for slot in slots {
                cards = cards.push(Self::slot_card(slot, width));
            }
            cards.into()
        };
        let body = column::with_capacity(3)
            .push(widget::text::title3(fl!("envelope-ask")))
            .push(style::body(self.printer_title().to_owned(), style::muted))
            .push(cards)
            .spacing(sp.space_xs);
        let buttons = vec![
            button::standard(fl!("envelope-cancel"))
                .on_press(Message::Back)
                .into(),
        ];
        column::with_capacity(2)
            .push(
                widget::scrollable(widget::container(body).padding([sp.space_xs, sp.space_l]))
                    .height(Length::Fill),
            )
            .push(self.footer(None, buttons, None))
            .into()
    }

    fn mark_page(&self) -> Element<'_, Message> {
        let sp = theme::spacing();
        let slot = self.slot().unwrap_or(Slot::Rear);
        let how = match slot {
            Slot::Rear => fl!("envelope-mark"),
            Slot::Front => fl!("envelope-mark-front"),
            Slot::Tray => fl!("envelope-mark-tray"),
        };
        let width = (self.width - FRAME - 2.0 * f32::from(sp.space_xl)).min(360.0);
        let body = column::with_capacity(4)
            .push(widget::text::title4(fl!("envelope-mark-title")))
            .push(style::body(how, style::muted))
            .push(Self::scene(slot, art::Sheet::Marked, width, false))
            .push(Self::other_slot())
            .spacing(sp.space_s);
        let mut print = button::suggested(fl!("envelope-print-sheet"));
        if !self.sending {
            print = print.on_press(Message::PrintSheet);
        }
        let buttons = vec![
            button::standard(fl!("envelope-cancel"))
                .on_press(Message::Back)
                .into(),
            print.into(),
        ];
        column::with_capacity(2)
            .push(
                widget::scrollable(widget::container(body).padding([sp.space_s, sp.space_xl]))
                    .height(Length::Fill),
            )
            .push(self.footer(None, buttons, self.said.clone()))
            .into()
    }

    /// The envelope is sent. The window stays, for the person to see what comes out.
    fn sent_page(&self) -> Element<'_, Message> {
        let sp = theme::spacing();
        let title = fl!("envelope-sent", printer = self.printer_title());
        let asking = self.learned().is_none();
        let title = column::with_capacity(2)
            .push(widget::text::title3(title))
            .push_maybe(self.other_paper());
        let question = asking.then(|| widget::text::title4(fl!("envelope-right")));
        let body = column::with_capacity(4)
            .push(title)
            .push_maybe(self.printed())
            .push_maybe(question)
            .spacing(sp.space_m);
        if asking {
            let buttons = vec![
                button::standard(fl!("envelope-no"))
                    .on_press(Message::CameOutWrong)
                    .into(),
                button::suggested(fl!("envelope-yes"))
                    .on_press(Message::Right)
                    .into(),
            ];
            return self.asked(body.into(), None, buttons);
        }
        let wrong = button::standard(fl!("envelope-wrong")).on_press(Message::CameOutWrong);
        let narrow = self.width < NARROW;
        let (body, first): (_, Option<Element<'_, Message>>) = if narrow {
            (body.push(wrong), None)
        } else {
            (body, Some(wrong.into()))
        };
        let buttons = vec![
            button::standard(fl!("envelope-another"))
                .on_press(Message::Another)
                .into(),
            button::suggested(fl!("envelope-done"))
                .on_press(Message::Close)
                .into(),
        ];
        self.asked(body.into(), first, buttons)
    }

    /// A page of `body` over its buttons.
    fn asked<'a>(
        &self,
        body: Element<'a, Message>,
        first: Option<Element<'a, Message>>,
        buttons: Vec<Element<'a, Message>>,
    ) -> Element<'a, Message> {
        let sp = theme::spacing();
        column::with_capacity(2)
            .push(
                widget::scrollable(
                    widget::container(body)
                        .padding([sp.space_xs, sp.space_l])
                        .width(Length::Fill),
                )
                .height(Length::Fill),
            )
            .push(self.footer(first, buttons, None))
            .into()
    }

    /// While the job is in the printer: how it goes in, and what the printer waits for.
    fn printing_page(&self) -> Element<'_, Message> {
        let sp = theme::spacing();
        let (Some(followed), Some(slot), Some(feed)) = (&self.followed, self.slot(), self.feed())
        else {
            return self.envelope_page();
        };
        let (title, sheet) = if followed.sheet {
            (fl!("envelope-printing-sheet"), art::Sheet::Marked)
        } else {
            let lie = envelope::lie(slot, feed.side);
            (fl!("envelope-printing"), art::Sheet::Envelope(lie))
        };
        let failed = followed.doing == Doing::Failed;
        let state: Element<'_, Message> = match followed.doing {
            Doing::UnderWay | Doing::Done => {
                style::body(fl!("envelope-under-way"), style::muted).into()
            }
            Doing::WantsPaper if slot == Slot::Front => {
                style::body(fl!("envelope-push"), style::warning).into()
            }
            Doing::WantsPaper => style::body(fl!("envelope-asks-paper"), style::warning).into(),
            Doing::Trouble(trouble) => {
                style::body(crate::words::trouble(trouble), style::warning).into()
            }
            Doing::Failed => style::body(fl!("envelope-not-printed"), style::warning).into(),
        };
        let head = column::with_capacity(3)
            .push(widget::text::title3(title))
            .push(style::body(
                format!("{} \u{b7} {}", self.printer_title(), where_words(slot)),
                style::muted,
            ))
            .push(state)
            .spacing(sp.space_xxs);
        let width = self.scene_width().min(400.0);
        let body = column::with_capacity(2)
            .push(head)
            .push(Self::scene(slot, sheet, width, false))
            .spacing(sp.space_s);
        let mut buttons: Vec<Element<'_, Message>> = vec![
            button::standard(fl!("envelope-cancel"))
                .on_press(Message::GiveUp)
                .into(),
        ];
        if failed {
            let again = button::suggested(fl!("envelope-try-again")).on_press(Message::TryAgain);
            buttons.push(again.into());
        }
        self.asked(body.into(), None, buttons)
    }

    /// The three ways an envelope comes out wrong; each tells what the printer does.
    fn wrong_page(&self) -> Element<'_, Message> {
        let sp = theme::spacing();
        let Some(feed) = self.feed() else {
            return self.envelope_page();
        };
        let mut cards = column::with_capacity(3).spacing(sp.space_s);
        let ways = [(true, false), (false, true), (false, false)];
        for some in ways.chunks(if self.width < NARROW { 1 } else { 3 }) {
            let mut line = row::with_capacity(3).spacing(sp.space_s);
            for &(front, upright) in some {
                let side = if front {
                    fl!("envelope-on-front")
                } else {
                    fl!("envelope-on-flap")
                };
                let way = if upright {
                    fl!("envelope-upright")
                } else {
                    fl!("envelope-upside-down")
                };
                let art = art::printed(front, upright);
                line = line.push(self.card(feed.corrected(front, upright), art, side, way));
            }
            cards = cards.push(line);
        }
        let head = column::with_capacity(2)
            .push(widget::text::title3(fl!("envelope-wrong-title")))
            .push(style::body(fl!("envelope-wrong-how"), style::muted));
        let body = column::with_capacity(2)
            .push(head)
            .push(cards)
            .spacing(sp.space_m);
        let mut next = button::suggested(fl!("envelope-continue"));
        if self.picked.is_some() {
            next = next.on_press(Message::Continue);
        }
        let test = button::standard(fl!("envelope-test")).on_press(Message::Test);
        let buttons = vec![
            button::standard(fl!("envelope-cancel"))
                .on_press(Message::Back)
                .into(),
            next.into(),
        ];
        self.asked(body.into(), Some(test.into()), buttons)
    }

    fn sheet_card(&self, feed: Feed) -> Element<'_, Message> {
        let side = match feed.side {
            Side::Facing => fl!("envelope-facing"),
            Side::Back => fl!("envelope-on-back"),
        };
        let stamp = match feed.stamp {
            End::Top => fl!("envelope-stamp-top"),
            End::Bottom => fl!("envelope-stamp-bottom"),
        };
        self.card(feed, art::sheet(feed), side, stamp)
    }

    /// An answer to choose, which tells that the printer prints by `feed`.
    fn card(&self, feed: Feed, art: Vec<u8>, name: String, more: String) -> Element<'_, Message> {
        let sp = theme::spacing();
        let selected = self.picked == Some(feed);
        let content = column::with_capacity(3)
            .push(picture(art))
            .push(widget::text::body(name))
            .push(style::caption(more, style::muted))
            .spacing(sp.space_xxxs)
            .align_x(Alignment::Center)
            .width(Length::Fill);
        let inside = style::row(content, selected, selected).padding([sp.space_s, sp.space_xxs]);
        // Each picture stands on a card of its own, the chosen one tinted and ringed.
        button::custom(style::card(inside).padding(0))
            .class(theme::Button::MenuItem)
            .padding(0)
            .selected(selected)
            .width(Length::Fill)
            .on_press(Message::Picked(feed))
            .into()
    }

    fn pick_page(&self) -> Element<'_, Message> {
        let sp = theme::spacing();
        let feeds = [
            (Side::Facing, End::Bottom),
            (Side::Facing, End::Top),
            (Side::Back, End::Bottom),
            (Side::Back, End::Top),
        ]
        .map(|(side, stamp)| Feed { side, stamp });
        let per_row = if self.width < NARROW { 2 } else { 4 };
        let mut cards = column::with_capacity(2).spacing(sp.space_s);
        for some in feeds.chunks(per_row) {
            let mut line = row::with_capacity(per_row).spacing(sp.space_s);
            for &feed in some {
                line = line.push(self.sheet_card(feed));
            }
            cards = cards.push(line);
        }
        let printer = self.printer_title();
        let how = if self.slot() == Some(Slot::Rear) {
            fl!("envelope-pick", printer = printer)
        } else {
            fl!("envelope-pick-flat", printer = printer)
        };
        let body = column::with_capacity(3)
            .push(widget::text::title4(fl!("envelope-pick-title")))
            .push(style::body(how, style::muted))
            .push(cards)
            .spacing(sp.space_s);
        let mut next = button::suggested(fl!("envelope-continue"));
        if self.picked.is_some() {
            next = next.on_press(Message::Continue);
        }
        let again = button::standard(fl!("envelope-sheet-again")).on_press(Message::Again);
        let mut buttons = vec![
            button::standard(fl!("envelope-cancel"))
                .on_press(Message::Back)
                .into(),
        ];
        // Three buttons do not fit side by side in a narrow window.
        let body = if self.width < NARROW {
            body.push(again)
        } else {
            buttons.push(again.into());
            body
        };
        buttons.push(next.into());
        column::with_capacity(2)
            .push(
                widget::scrollable(widget::container(body).padding([sp.space_s, sp.space_xl]))
                    .height(Length::Fill),
            )
            .push(self.footer(None, buttons, None))
            .into()
    }
}

impl Application for App {
    type Executor = cosmic::executor::Default;
    type Flags = Flags;
    type Message = Message;
    const APP_ID: &'static str = APP_ID;

    fn core(&self) -> &Core {
        &self.core
    }

    fn core_mut(&mut self) -> &mut Core {
        &mut self.core
    }

    fn init(core: Core, flags: Flags) -> (Self, Task<Message>) {
        let mut memory = Memory::load(&flags.folder);
        if let Some(printer) = flags.printer {
            memory.printer = Some(printer);
        }
        let to = Content::with_text(&memory.to);
        let from = Content::with_text(&memory.from);
        let mut app = App {
            core,
            client: flags.client,
            folder: flags.folder,
            memory,
            fonts: None,
            printers: Vec::new(),
            printer_names: Vec::new(),
            printer: None,
            listed: false,
            offered: None,
            size_names: Vec::new(),
            size: 0,
            to,
            from,
            people: Directory::new(),
            sender: people::sender(),
            suggestions: Vec::new(),
            books: false,
            list: None,
            preview: None,
            too_long: false,
            width: 920.0,
            height: 600.0,
            page: Page::Envelope,
            asked_from: Page::Envelope,
            opened: Instant::now(),
            picked: None,
            sending: false,
            unsaved: false,
            said: None,
            loaded: Vec::new(),
            testing: false,
            followed: None,
            to_id: widget::Id::unique(),
            entered: false,
            from_id: widget::Id::unique(),
            following: Following::new(following::WINDOW),
        };
        app.set_header_title(fl!("envelope-title"));
        app.core.nav_bar_set_toggled(false);
        let title = match app.core.main_window_id() {
            Some(id) => app.set_window_title(fl!("envelope-title"), id),
            None => Task::none(),
        };
        let family = Fonts::desktop_family();
        let fonts = off(move || LoadedFonts(Fonts::system(&family)), Message::Fonts);
        let client = app.client.clone();
        let printers = off(move || read_printers(&client), Message::Printers);
        app.suggest();
        let books = cosmic::iced::Task::run(people::watch(), |change| {
            cosmic::Action::App(Message::People(change))
        });
        cosmic_ext_log::debug!("ready", "envelope window started");
        (app, Task::batch([title, fonts, printers, books]))
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Fonts(LoadedFonts(fonts)) => self.fonts = Some(fonts),
            Message::Printers(Ok((printers, default))) => {
                self.listed = true;
                self.printer_names = printers.iter().map(|(_, title)| title.clone()).collect();
                self.printers = printers;
                let find = |name: &Option<String>| {
                    let name = name.as_deref()?;
                    self.printers.iter().position(|(n, _)| n == name)
                };
                let at = find(&self.memory.printer)
                    .or_else(|| find(&default))
                    .or_else(|| (!self.printers.is_empty()).then_some(0));
                cosmic_ext_log::debug!(
                    "envelope-printers",
                    "envelope: {} printers",
                    self.printers.len()
                );
                if let Some(at) = at {
                    let task = self.pick_printer(at);
                    self.redraw();
                    return task;
                }
            }
            Message::Printers(Err(why)) => self.said = Some(why),
            Message::Offered(queue, offered) => {
                if self.queue() != Some(queue.as_str()) {
                    return Task::none();
                }
                match offered {
                    Ok(offered) => {
                        let offers = &offered.sizes.offers;
                        self.size_names = offers.iter().map(|o| size_words(o.kind)).collect();
                        let last = self.memory.sizes.get(&queue);
                        self.size = last
                            .and_then(|m| offers.iter().position(|o| o.kind.media() == m))
                            .unwrap_or(0);
                        cosmic_ext_log::debug!(
                            "envelope-sizes",
                            "envelope: {} sizes",
                            offers.len()
                        );
                        self.offered = Some(offered);
                        self.settle_slot();
                    }
                    Err(why) => self.said = Some(why),
                }
            }
            Message::Loaded(queue, loaded) => {
                if self.queue() == Some(queue.as_str()) {
                    self.loaded = loaded;
                }
                return Task::none();
            }
            Message::To(action) => {
                let edit = action.is_edit();
                self.to.perform(action);
                if !edit {
                    return Task::none();
                }
                self.memory.to = self.to.text().trim_end_matches('\n').to_owned();
                self.said = None;
                self.save();
            }
            Message::From(action) => {
                let edit = action.is_edit();
                self.from.perform(action);
                if !edit {
                    return Task::none();
                }
                self.memory.from = self.from.text().trim_end_matches('\n').to_owned();
                self.save();
            }
            Message::FromOn(on) => {
                self.memory.from_on = on;
                self.save();
            }
            Message::People(people::Change::Service(answers)) => {
                self.books = answers;
                if !answers {
                    self.list = None;
                }
                return Task::none();
            }
            Message::People(change) => {
                people::apply(&mut self.people, change);
                self.suggest();
                let room = self.list_room();
                if let Some(list) = &mut self.list
                    && list.people_changed(&self.people, self.sender.as_deref(), room)
                {
                    return list.focus();
                }
                return Task::none();
            }
            Message::OpenList => {
                let list =
                    contacts::List::new(&self.people, self.sender.as_deref(), self.list_room());
                let focus = list.focus();
                self.list = Some(list);
                return focus;
            }
            Message::List(message) => return self.list_message(message),
            Message::Suggestion(at) => {
                if let Some(found) = self.suggestions.get(at) {
                    self.fill(found.address.clone());
                }
            }
            Message::Size(at) => {
                self.size = at;
                if let (Some(queue), Some(offer)) = (self.queue(), self.offer()) {
                    let (queue, media) = (queue.to_owned(), offer.kind.media().to_owned());
                    self.memory.sizes.insert(queue, media);
                    self.save();
                }
            }
            Message::Printer(at) => {
                let task = self.pick_printer(at);
                self.memory.printer = self.queue().map(str::to_owned);
                self.save();
                self.redraw();
                return task;
            }
            Message::Print | Message::Enter => {
                if self.page == Page::Load {
                    if self.opened.elapsed() >= UNREAD {
                        return self.print_envelope();
                    }
                } else if self.page == Page::Envelope && matches!(message, Message::Print) {
                    return self.print();
                }
                return Task::none();
            }
            Message::Test => {
                self.open_mark();
                if self.slot().is_none() {
                    self.asked_from = Page::Envelope;
                    self.page = Page::Slot;
                }
            }
            Message::OtherSlot => {
                self.asked_from = self.page;
                self.page = Page::Slot;
                self.said = None;
            }
            Message::Slot(slot) => {
                if let Some(queue) = self.queue().map(str::to_owned) {
                    self.memory.slots.insert(queue.clone(), slot.into());
                    self.memory.use_slot(&queue, slot);
                    self.save();
                    if self.testing {
                        self.page = Page::Mark;
                    } else {
                        return self.go_on();
                    }
                }
            }
            Message::Printed(sent) => {
                self.sending = false;
                match sent {
                    Ok(job) => {
                        let address = self.memory.to.clone();
                        self.memory.printed_to(&address);
                        self.save();
                        cosmic_ext_log::debug!("envelope-sent", "envelope sent");
                        return self.follow(job, false);
                    }
                    Err(why) => self.said = Some(why),
                }
            }
            Message::PrintSheet => return self.print_sheet(),
            Message::SheetPrinted(sent) => {
                self.sending = false;
                match sent {
                    Ok(job) => {
                        cosmic_ext_log::debug!("sheet-sent", "test sheet sent");
                        return self.follow(job, true);
                    }
                    Err(why) => self.said = Some(why),
                }
            }
            Message::Looked(job, look) => {
                if self.followed.as_ref().is_some_and(|f| f.job == job) {
                    return self.looked(look);
                }
                return Task::none();
            }
            Message::TryAgain => {
                let Some(followed) = self.followed.take() else {
                    return Task::none();
                };
                // The server may hold it to send it again by itself.
                let (client, job) = (self.client.clone(), followed.job);
                std::thread::spawn(move || client.cancel(job));
                return if followed.sheet {
                    self.open_mark();
                    self.print_sheet()
                } else {
                    self.open_load();
                    self.print_envelope()
                };
            }
            Message::GiveUp => {
                if let Some(followed) = self.followed.take() {
                    let (client, job) = (self.client.clone(), followed.job);
                    std::thread::spawn(move || client.cancel(job));
                    if followed.sheet {
                        self.open_mark();
                    } else {
                        self.open_load();
                    }
                }
            }
            Message::Picked(feed) => self.picked = Some(feed),
            Message::Continue => {
                if let (Some(queue), Some(slot), Some(feed)) =
                    (self.queue().map(str::to_owned), self.slot(), self.picked)
                {
                    self.memory.learned(&queue, slot, feed);
                    self.save();
                    return self.go_on();
                }
            }
            Message::Again => self.open_mark(),
            Message::CameOutWrong => {
                self.page = Page::Wrong;
                self.picked = None;
                self.said = None;
            }
            Message::Right => {
                // Not by the second click of a double one on Print.
                if self.opened.elapsed() >= UNREAD
                    && let (Some(queue), Some(slot), Some(feed)) =
                        (self.queue().map(str::to_owned), self.slot(), self.feed())
                {
                    self.memory.learned(&queue, slot, feed);
                    self.save();
                }
            }
            Message::Another => {
                self.fill(String::new());
                self.page = Page::Envelope;
                self.suggest();
                self.redraw();
                return cosmic::iced::widget::operation::focus(self.to_id.clone());
            }
            Message::Back => {
                self.page = if self.page == Page::Slot {
                    self.asked_from
                } else {
                    Page::Envelope
                };
                // Back on the page before it is read again.
                self.opened = Instant::now();
                self.said = None;
            }
            Message::Focus(back) => {
                return if back {
                    cosmic::iced::widget::operation::focus_previous()
                } else {
                    cosmic::iced::widget::operation::focus_next()
                };
            }
            Message::Focused(focused) => {
                self.following.hold(focused);
                if focused && !std::mem::replace(&mut self.entered, true) {
                    return cosmic::iced::widget::operation::focus(self.to_id.clone());
                }
                return Task::none();
            }
            Message::Close => return cosmic::iced::exit(),
        }
        self.suggest();
        self.redraw();
        Task::none()
    }

    fn on_window_resize(&mut self, id: window::Id, width: f32, height: f32) {
        if self.core.main_window_id() != Some(id) {
            return;
        }
        self.height = height;
        let room = self.list_room();
        if let Some(list) = &mut self.list {
            list.fit(room);
        }
        if self.width != width {
            self.width = width;
            self.redraw();
        }
    }

    fn on_escape(&mut self) -> Task<Message> {
        if matches!(self.page, Page::Envelope | Page::Printing) {
            Task::none()
        } else {
            self.update(Message::Back)
        }
    }

    fn subscription(&self) -> Subscription<Message> {
        let focus = event::listen_with(|event, _, _| match event {
            Event::Window(window::Event::Focused) => Some(Message::Focused(true)),
            Event::Window(window::Event::Unfocused) => Some(Message::Focused(false)),
            _ => None,
        });
        if self.list.is_some() {
            let keys = event::listen_with(|event, _, _| match event {
                Event::Keyboard(keyboard::Event::KeyPressed { key, modifiers, .. }) => {
                    list_key(&key, modifiers).or_else(|| shortcut(&key, modifiers))
                }
                _ => None,
            });
            return Subscription::batch([focus, keys]);
        }
        let keys = event::listen_with(|event, status, _| match event {
            Event::Keyboard(keyboard::Event::KeyPressed {
                key,
                modifiers,
                repeat: false,
                ..
            }) => {
                // Enter in a field or on a button is theirs.
                if key == Key::Named(Named::Enter) && modifiers.is_empty() {
                    (status == event::Status::Ignored).then_some(Message::Enter)
                } else {
                    shortcut(&key, modifiers)
                }
            }
            _ => None,
        });
        Subscription::batch([focus, keys])
    }

    fn dbus_activation(&mut self, message: cosmic::dbus_activation::Message) -> Task<Message> {
        // A second start: this window is the answer.
        let raise = match self.core.main_window_id() {
            Some(id) => window::gain_focus(id),
            None => Task::none(),
        };
        if let cosmic::dbus_activation::Details::ActivateAction { action, args } = message.msg
            && action == SHOW_PRINTER
            && let [queue] = args.as_slice()
            && let Some(at) = self.printers.iter().position(|(n, _)| n == queue)
            && self.printer != Some(at)
        {
            let task = self.update(Message::Printer(at));
            return Task::batch([task, raise]);
        }
        raise
    }

    fn header_start(&self) -> Vec<Element<'_, Message>> {
        let icon = widget::icon(crate::icons::envelope()).size(20);
        vec![
            widget::container(icon)
                .padding([0, theme::spacing().space_xxs])
                .into(),
        ]
    }

    fn view(&self) -> Element<'_, Message> {
        self.over(match self.page {
            Page::Envelope => self.envelope_page(),
            Page::Slot => self.slot_page(),
            Page::Load => self.load_page(),
            Page::Mark => self.mark_page(),
            Page::Pick => self.pick_page(),
            Page::Sent => self.sent_page(),
            Page::Wrong => self.wrong_page(),
            Page::Printing => self.printing_page(),
        })
    }
}

/// What a key does in the list of contacts.
fn list_key(key: &Key, modifiers: Modifiers) -> Option<Message> {
    use contacts::Message as In;
    let Key::Named(key) = key else {
        return None;
    };
    if !modifiers.is_empty() && *key != Named::Tab {
        return None;
    }
    let message = match key {
        Named::ArrowUp => In::Step(-1, false),
        Named::ArrowDown => In::Step(1, false),
        Named::PageUp => In::Step(-1, true),
        Named::PageDown => In::Step(1, true),
        Named::Enter => In::Enter,
        // Tab leaves the list for the next control.
        Named::Escape | Named::Tab => In::Close,
        _ => return None,
    };
    Some(Message::List(message))
}

fn shortcut(key: &Key, modifiers: Modifiers) -> Option<Message> {
    if key == &Key::Named(Named::Escape) || modifiers != Modifiers::CTRL {
        return None;
    }
    match key {
        Key::Character(c) if c.eq_ignore_ascii_case("p") => Some(Message::Print),
        Key::Character(c) if matches!(c.as_str(), "q" | "w" | "Q" | "W") => Some(Message::Close),
        _ => None,
    }
}

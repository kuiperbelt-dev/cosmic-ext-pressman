//! Setting printers up: what the Add printer and Setup pages do.

use std::time::Duration;

use cosmic::Element;
use cosmic::app::Task;
use cosmic::iced::widget::operation::focus;
use cosmic::widget::{self, Id};
use pressman_core::words::PrinterStatus;
use pressman_core::{Choice, Finding, Found, Printer, Progress, Quality, Setup};

use super::app::{App, Message};
use crate::model::{Link, Tab};
use crate::setup::{self, AddPage, Field, Lookup, NameEdit, Refused, Removal};
use crate::setup_worker::{Refusal, Reply};
use crate::worker::Act;
use crate::{UNDO_FOR, fl};

/// A search that has found nothing after this long says so.
const NOTHING_YET: Duration = Duration::from_secs(3);
/// A pause in the typing of an address after which it is looked up.
const TYPED: Duration = Duration::from_millis(800);
/// An Escape that takes the keyboard from the name field arrives within this.
const LEFT: Duration = Duration::from_millis(150);

pub const NAME_FIELD: &str = "printer-name-field";
pub const ADDRESS_FIELD: &str = "printer-address-field";
pub const CANCEL_BUTTON: &str = "printer-remove-cancel";

/// The widget id of a choice in the open menu.
pub fn choice_id(at: usize) -> Id {
    Id::new(format!("printer-choice-{at}"))
}

#[derive(Clone, Debug)]
pub enum SetupMessage {
    Reply(Box<Reply>),
    OpenAdd,
    CloseAdd,
    SearchAgain,
    /// The search has run for a while.
    Waited(u64),
    Add(String),
    EnterAddress,
    BackToFound,
    Address(String),
    AddressPaused(u64),
    AddressEntered,
    AddAtAddress,
    NameStart,
    Name(String),
    NameDone,
    /// The keyboard has left the name field.
    NameLeft,
    NameLeftFor(u64),
    MakeDefault,
    Choose(Field),
    CloseChoice,
    Pick(Choice),
    UsePaper(String),
    KeepOne,
    Remove,
    RemoveNow,
    RemoveCancel,
    TestPage(widget::ToastId, String),
    UndoQuality(widget::ToastId, String, Quality),
    Nothing,
}

/// What the Setup page calls the setting that `choice` changes.
fn setting_name(choice: &Choice) -> Option<String> {
    Some(match choice {
        Choice::Name(_) | Choice::Default => return None,
        Choice::Paper(_) => fl!("paper-size"),
        Choice::PaperType(_) => fl!("paper-type"),
        Choice::Quality(_) => fl!("quality"),
        Choice::Borderless(_) => fl!("borderless"),
        Choice::Tray(_) => fl!("paper-tray"),
        Choice::Sides(_) => fl!("print-on"),
        Choice::Color(_) => fl!("ink"),
    })
}

fn later(after: Duration, message: SetupMessage) -> Task<Message> {
    cosmic::iced::Task::perform(tokio::time::sleep(after), move |()| {
        cosmic::Action::App(Message::Setup(message.clone()))
    })
}

impl App {
    /// The choices of the open menu as words, and the one that is set.
    pub(super) fn choices(&self, field: Field) -> Vec<(String, Choice, bool)> {
        let Some(now) = &self.setting.setup else {
            return Vec::new();
        };
        match field {
            Field::Paper => setup::papers(now)
                .into_iter()
                .map(|(media, words)| {
                    let set = now.paper.as_ref() == Some(&media);
                    (words, Choice::Paper(media), set)
                })
                .collect(),
            Field::PaperType => setup::paper_types(now)
                .into_iter()
                .map(|(id, words)| {
                    let set = now.paper_type.as_ref() == Some(&id);
                    (words, Choice::PaperType(id), set)
                })
                .collect(),
            Field::Quality => now
                .quality_choices
                .iter()
                .map(|&q| {
                    (
                        setup::quality_words(q),
                        Choice::Quality(q),
                        now.quality == Some(q),
                    )
                })
                .collect(),
            Field::Tray => setup::trays(now)
                .into_iter()
                .map(|(id, words)| {
                    let set = now.tray.as_ref() == Some(&id);
                    (words, Choice::Tray(id), set)
                })
                .collect(),
            Field::Sides => now
                .sides_choices
                .iter()
                .map(|&s| {
                    (
                        setup::sides_words(s),
                        Choice::Sides(s),
                        now.sides == Some(s),
                    )
                })
                .collect(),
            Field::Color => now
                .color_choices
                .iter()
                .map(|&c| {
                    (
                        setup::color_words(c),
                        Choice::Color(c),
                        now.color == Some(c),
                    )
                })
                .collect(),
        }
    }

    /// The setup of the printer on screen, when it has been read.
    /// The picture of a printer that is set up, with what its announcement adds.
    pub(super) fn picture_of<'a>(
        &self,
        printer: &Printer,
        width: f32,
    ) -> Option<Element<'a, Message>> {
        let mut machine = printer.machine.clone();
        if let Some(&(scans, fax)) = self.setting.overview.announced.get(&printer.name) {
            machine.announce(scans, fax);
        }
        let status = PrinterStatus::of(printer);
        crate::icons::picture(printer.kind, &machine, width, Some(status))
    }

    pub(super) fn shown_setup(&self) -> Option<&Setup> {
        let printer = self.model.printer()?;
        self.setting
            .setup
            .as_ref()
            .filter(|s| s.queue == printer.name)
    }

    /// Whether the Add printer page is shown.
    pub(super) fn adding_printers(&self) -> bool {
        self.setting.add.is_some()
    }

    fn search(&mut self) -> Task<Message> {
        self.setting.searches += 1;
        let number = self.setting.searches;
        let search = self.setter.search(number);
        if let Some(page) = &mut self.setting.add {
            page.number = number;
            page.search = Some(search);
            page.found.clear();
            page.finished = None;
            page.long = false;
        }
        later(NOTHING_YET, SetupMessage::Waited(number))
    }

    fn open_add(&mut self, unasked: bool) -> Task<Message> {
        let name = self.leave_name();
        self.menu = None;
        self.drag = None;
        self.close_drawer();
        self.setting.choosing = None;
        self.setting.failed.clear();
        self.model.clear_selection();
        if let Some(page) = &mut self.setting.add {
            page.by_address = false;
            page.unasked &= unasked;
            return name;
        }
        self.setting.add = Some(AddPage {
            number: 0,
            search: None,
            found: Vec::new(),
            finished: None,
            long: false,
            by_address: false,
            lookup: Lookup::default(),
            unasked,
        });
        Task::batch([name, self.search()])
    }

    /// Leaving the page ends its search.
    pub(super) fn close_add(&mut self) {
        self.setting.add = None;
        self.setting.failed.clear();
    }

    /// Ends an edit of the name, keeping what was typed.
    pub(super) fn leave_name(&mut self) -> Task<Message> {
        if let Some(edit) = self.setting.name.take() {
            let name = edit.text.trim();
            if !name.is_empty() && name != edit.was {
                self.setting.refused = None;
                self.setter
                    .choose(&edit.queue, Choice::Name(name.to_owned()));
            }
        }
        Task::none()
    }

    /// Keeps the pages in step with the printers: the Add printer page where there are none, the setup of the printer
    /// on screen, and what looks wrong.
    pub(super) fn follow_setup(&mut self) -> Task<Message> {
        let mut tasks = Vec::new();
        match self.model.link {
            Link::Up if self.model.printers.is_empty() => {
                if self.setting.add.is_none() {
                    tasks.push(self.open_add(true));
                }
            }
            Link::Up => {
                if self.setting.add.as_ref().is_some_and(|p| p.unasked)
                    && self.setting.adding.is_empty()
                    && self.setting.added.is_none()
                {
                    self.close_add();
                }
            }
            Link::Lost => self.close_add(),
            Link::Connecting => {}
        }
        if let Some(added) = &self.setting.added
            && self.model.printers.iter().any(|p| p.name == *added)
        {
            let added = added.clone();
            self.setting.added = None;
            tasks.push(self.show_added(&added));
        }
        let looked: Vec<_> = self
            .model
            .printers
            .iter()
            .map(|p| {
                let (name, title) = (p.name.clone(), p.title.clone());
                (name, title, p.address.clone(), p.paper.clone())
            })
            .collect();
        if self.model.link == Link::Up && self.setting.looked_over.as_ref() != Some(&looked) {
            self.setting.looked_over = Some(looked);
            self.setting.overviews += 1;
            self.setter.overview(self.setting.overviews);
        }
        let on_setup = self.model.tab() == Tab::Setup && self.setting.add.is_none();
        if on_setup {
            self.model.stay();
        }
        let printer = self.model.printer().filter(|_| on_setup).cloned();
        let Some(printer) = printer else {
            self.setting.asked_for = None;
            return Task::batch(tasks);
        };
        if self.setting.asked_for.as_ref() != Some(&printer) {
            let another = self
                .setting
                .asked_for
                .as_ref()
                .is_none_or(|p| p.name != printer.name);
            if another {
                tasks.push(self.leave_name());
                self.setting.choosing = None;
                self.setting.for_me = false;
                self.setting.refused = None;
                self.setter.web(&printer.name);
            }
            self.setter.read(&printer.name);
            self.setting.asked_for = Some(printer);
        }
        Task::batch(tasks)
    }

    /// The Setup page of the printer just added, and that it was.
    fn show_added(&mut self, queue: &str) -> Task<Message> {
        let title = self
            .model
            .printers
            .iter()
            .find(|p| p.name == queue)
            .map_or_else(|| queue.to_owned(), |p| p.title.clone());
        let here = self.setting.add.is_some();
        let mut shown = Task::none();
        if here {
            self.close_add();
            self.model.pick(queue);
            shown = self.show_tab(Tab::Setup);
        }
        let queue = queue.to_owned();
        let takes_pdf = !self
            .model
            .printers
            .iter()
            .any(|p| p.name == queue && p.no_pdf);
        let action = takes_pdf.then(|| {
            let message = move |id| Message::Setup(SetupMessage::TestPage(id, queue.clone()));
            (fl!("print-test-page"), Box::new(message) as _)
        });
        let words = fl!("toast-added", name = title);
        Task::batch([shown, self.say_with(words, action, UNDO_FOR)])
    }

    fn add(&mut self, found: Found) -> Task<Message> {
        if found.needs_driver || self.setting.adding.contains_key(&found.id) {
            return Task::none();
        }
        let address = found.address.clone();
        self.setting.adding.insert(found.id.clone(), address);
        self.setting.failed.remove(&found.id);
        self.setter.add(found);
        Task::none()
    }

    fn on_screen(&self, queue: &str) -> bool {
        self.model.printer().is_some_and(|p| p.name == queue)
    }

    fn setup_reply(&mut self, reply: Reply) -> Task<Message> {
        match reply {
            Reply::Search(number, progress) => {
                let Some(page) = self.setting.add.as_mut().filter(|p| p.number == number) else {
                    return Task::none();
                };
                match progress {
                    Progress::Found(mut found) => {
                        found.retain(|f| f.queue.is_none());
                        setup::merge(&mut page.found, found);
                    }
                    Progress::Finished(how) => page.finished = Some(how),
                }
            }
            Reply::Looked(number, answer) => {
                if let Some(page) = &mut self.setting.add {
                    page.lookup.answered(number, answer);
                }
            }
            Reply::Added { id, name, result } => {
                self.setting.adding.remove(&id);
                match result {
                    Ok(queue) => {
                        self.setting.added = Some(queue);
                        self.worker.ask(Act::Look);
                    }
                    Err(why) => {
                        if self.setting.add.is_some() {
                            self.setting.failed.insert(id, why);
                        } else {
                            let words = if why == Refusal::NotYet {
                                fl!("toast-not-yet", name = name)
                            } else {
                                fl!("toast-not-added", name = name)
                            };
                            return self.say(words, None, UNDO_FOR);
                        }
                    }
                }
            }
            // An answer about another printer than the one on screen is dropped: the page of
            // this one would lose what it shows.
            Reply::Setup(now) => {
                if self.on_screen(&now.queue) {
                    self.setting.setup = Some(*now);
                }
            }
            Reply::Chosen(queue, choice, result) => {
                match result {
                    Ok(stored) => {
                        if self.on_screen(&queue) {
                            self.setting.for_me =
                                stored == pressman_core::Stored::User && choice != Choice::Default;
                        }
                        self.setting.refused = None;
                        self.setting.looked_over = None;
                        self.worker.ask(Act::Look);
                        return self.quality_for_photos(&queue, &choice);
                    }
                    Err(why) => {
                        self.setting.unchanged = setting_name(&choice);
                        let place = match choice {
                            Choice::Name(_) => Refused::Name,
                            _ => Refused::Change,
                        };
                        self.setting.refused = Some((queue, place, why));
                    }
                }
                self.setting.looked_over = None;
                self.worker.ask(Act::Look);
            }
            Reply::Removed(queue, result) => {
                self.setting.looked_over = None;
                self.worker.ask(Act::Look);
                match result {
                    Ok(()) => {
                        let name = self.model.printers.iter().find(|p| p.name == queue);
                        if let Some(name) = name.map(|p| p.title.clone()) {
                            return self.say(fl!("toast-removed", name = name), None, UNDO_FOR);
                        }
                    }
                    Err(why) => self.setting.refused = Some((queue, Refused::Remove, why)),
                }
            }
            Reply::Overview(number, overview) => {
                if number == self.setting.overviews {
                    self.setting.overview = overview;
                }
            }
            Reply::Web(queue, url) => {
                if self.on_screen(&queue) {
                    self.setting.web = Some((queue, url));
                }
            }
        }
        Task::none()
    }

    /// Choosing photo paper takes the quality up to High, and says so.
    fn quality_for_photos(&mut self, queue: &str, choice: &Choice) -> Task<Message> {
        let Choice::PaperType(id) = choice else {
            return Task::none();
        };
        let now = self.setting.setup.as_ref().filter(|s| s.queue == queue);
        let Some(was) = now.and_then(|s| s.quality) else {
            return Task::none();
        };
        let high = now.is_some_and(|s| s.quality_choices.contains(&Quality::High));
        if !setup::is_photo_paper(id) || was == Quality::High || !high {
            return Task::none();
        }
        self.setter.choose(queue, Choice::Quality(Quality::High));
        let queue = queue.to_owned();
        let message = move |id| Message::Setup(SetupMessage::UndoQuality(id, queue.clone(), was));
        let action = (fl!("undo"), Box::new(message) as _);
        self.say_with(fl!("quality-set"), Some(action), UNDO_FOR)
    }

    /// The question before `queue` is removed. `keep`: the other queue of the same printer.
    fn ask_remove(&mut self, queue: &str, keep: Option<&str>) -> Task<Message> {
        let found = |q: &str| self.model.printers.iter().find(|p| p.name == q);
        let Some(printer) = found(queue) else {
            return Task::none();
        };
        let apart = |p: &pressman_core::Printer| super::view::full_name(&self.model.printers, p);
        let name = apart(printer);
        let keep = keep.and_then(found).map(|p| (p.name.clone(), apart(p)));
        let automatic = self.setting.overview.automatic.contains(queue)
            || self
                .setting
                .setup
                .as_ref()
                .is_some_and(|s| s.queue == queue && s.automatic);
        self.setting.removal = Some(Removal {
            queue: queue.to_owned(),
            name,
            keep,
            waiting: self.model.queued(queue).count(),
            automatic,
        });
        self.setting.choosing = None;
        focus(Id::new(CANCEL_BUTTON))
    }

    /// The queue of the set of `queue` that would stay, and one that would go.
    pub(super) fn twins(&self, queue: &str) -> Option<(String, String)> {
        let overview = &self.setting.overview;
        let others = overview.findings.iter().find_map(|f| match f {
            Finding::Twice { queue: q, others } if q == queue => Some(others),
            _ => None,
        })?;
        let mut all: Vec<&str> = self
            .model
            .printers
            .iter()
            .map(|p| p.name.as_str())
            .filter(|&n| n == queue || others.iter().any(|o| o == n))
            .collect();
        let default = overview.default.as_deref();
        let keep = setup::keeper(&all, default, &overview.automatic)?;
        all.retain(|&q| q != keep);
        let goes = all.first()?;
        Some((keep.to_owned(), (*goes).to_owned()))
    }

    pub(super) fn setup_message(&mut self, message: SetupMessage) -> Task<Message> {
        use SetupMessage as M;
        let queue = self.model.printer().map(|p| p.name.clone());
        match message {
            M::Reply(reply) => return self.setup_reply(*reply),
            M::OpenAdd => return self.open_add(false),
            M::CloseAdd => {
                if !self.model.printers.is_empty() {
                    self.close_add();
                }
            }
            M::SearchAgain => {
                self.setting.failed.clear();
                return self.search();
            }
            M::Waited(number) => {
                if let Some(page) = self.setting.add.as_mut().filter(|p| p.number == number) {
                    page.long = true;
                }
            }
            M::Add(id) => {
                let page = self.setting.add.as_ref();
                if let Some(found) = page.and_then(|p| p.found.iter().find(|f| f.id == id)) {
                    return self.add(found.clone());
                }
            }
            M::EnterAddress => {
                if let Some(page) = &mut self.setting.add {
                    page.by_address = true;
                    return focus(Id::new(ADDRESS_FIELD));
                }
            }
            M::BackToFound => {
                if let Some(page) = &mut self.setting.add {
                    page.by_address = false;
                }
            }
            M::Address(text) => {
                if let Some(page) = &mut self.setting.add {
                    let before = page.lookup.number();
                    let number = page.lookup.typed(text);
                    if number != before {
                        self.setting.failed.clear();
                        return later(TYPED, M::AddressPaused(number));
                    }
                }
            }
            M::AddressPaused(number) => return self.look_up(number),
            M::AddressEntered => {
                let number = self.setting.add.as_ref().map(|p| p.lookup.number());
                if let Some(number) = number {
                    return self.look_up(number);
                }
            }
            M::AddAtAddress => {
                let page = self.setting.add.as_ref();
                let answer = page.and_then(|p| p.lookup.answer.as_ref());
                if let Some(Ok(found)) = answer {
                    return self.add(found.clone());
                }
            }
            M::NameStart => {
                if let Some(now) = self.shown_setup() {
                    let (queue, name) = (now.queue.clone(), now.name.clone());
                    self.setting.name = Some(NameEdit {
                        queue,
                        text: name.clone(),
                        was: name,
                    });
                    self.setting.refused = None;
                    return focus(Id::new(NAME_FIELD));
                }
            }
            M::Name(text) => {
                if let Some(edit) = &mut self.setting.name {
                    edit.text = text;
                }
            }
            M::NameDone => return self.leave_name(),
            M::NameLeft => {
                // Escape takes the keyboard from the field before the window hears of the key.
                self.setting.lefts += 1;
                return later(LEFT, M::NameLeftFor(self.setting.lefts));
            }
            M::NameLeftFor(number) => {
                if number == self.setting.lefts {
                    return self.leave_name();
                }
            }
            M::MakeDefault => {
                if let Some(queue) = queue
                    && self.shown_setup().is_some_and(|s| !s.is_default)
                {
                    self.setter.choose(&queue, Choice::Default);
                }
            }
            M::Choose(field) => {
                if self.setting.choosing.is_some_and(|(f, _)| f == field) {
                    self.setting.choosing = None;
                } else {
                    let at = self.choices(field).iter().position(|c| c.2).unwrap_or(0);
                    self.setting.choosing = Some((field, at));
                    return focus(choice_id(at));
                }
            }
            M::CloseChoice => self.setting.choosing = None,
            M::Pick(choice) => {
                self.setting.choosing = None;
                if let Some(queue) = queue {
                    self.setter.choose(&queue, choice);
                }
            }
            M::UsePaper(media) => {
                if let Some(queue) = queue {
                    self.setter.choose(&queue, Choice::Paper(media));
                }
            }
            M::KeepOne => {
                if let Some((keep, goes)) = queue.and_then(|q| self.twins(&q)) {
                    return self.ask_remove(&goes, Some(&keep));
                }
            }
            M::Remove => {
                if let Some(queue) = queue {
                    return self.ask_remove(&queue, None);
                }
            }
            M::RemoveNow => {
                if let Some(removal) = self.setting.removal.take() {
                    // Jobs deleted and still to be taken back go with the printer.
                    if let Some(act) = self.model.commit() {
                        self.worker.ask(act);
                    }
                    if let Some((keep, _)) = &removal.keep {
                        self.model.pick(keep);
                    }
                    self.setting.refused = None;
                    self.setter.remove(&removal.queue);
                }
            }
            M::RemoveCancel => self.setting.removal = None,
            M::TestPage(toast, queue) => {
                self.dismiss(toast);
                let now = std::time::Instant::now();
                if let Some(act) = self.model.test_page(&queue, now) {
                    self.worker.ask(act);
                }
            }
            M::UndoQuality(toast, queue, was) => {
                self.dismiss(toast);
                self.setter.choose(&queue, Choice::Quality(was));
            }
            M::Nothing => {}
        }
        Task::none()
    }

    fn look_up(&mut self, number: u64) -> Task<Message> {
        let page = self.setting.add.as_mut();
        if let Some((number, address)) = page.and_then(|p| p.lookup.begin(number)) {
            self.setter.look(number, address);
        }
        Task::none()
    }

    /// Up and Down in the open menu of choices.
    pub(super) fn choice_step(&mut self, by: isize) -> Task<Message> {
        let Some((field, at)) = self.setting.choosing else {
            return Task::none();
        };
        let count = self.choices(field).len();
        if count == 0 {
            return Task::none();
        }
        let next = (at as isize + by).rem_euclid(count as isize) as usize;
        self.setting.choosing = Some((field, next));
        focus(choice_id(next))
    }

    /// What Escape closes of the setup, from the top. `false` when there was nothing.
    pub(super) fn escape_setup(&mut self) -> bool {
        if self.setting.choosing.take().is_some() || self.setting.removal.take().is_some() {
            return true;
        }
        // The field has given up the keyboard already; what was typed is dropped.
        if self.setting.name.take().is_some() {
            return true;
        }
        if let Some(page) = &mut self.setting.add {
            if page.by_address {
                page.by_address = false;
                return true;
            }
            if !self.model.printers.is_empty() {
                self.close_add();
                return true;
            }
        }
        false
    }

    /// Whether `why` is shown at the place `place` of the printer on screen.
    pub(super) fn refused(&self, place: Refused) -> Option<Refusal> {
        let printer = self.model.printer()?;
        self.setting
            .refused
            .as_ref()
            .filter(|(queue, at, _)| *queue == printer.name && *at == place)
            .map(|r| r.2)
    }
}

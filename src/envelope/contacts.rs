//! The list under the "Contacts" button: everybody with a postal address, with a search. Only the
//! rows in sight are built.

use contacts_core::Directory;
use cosmic::iced::widget::scrollable::AbsoluteOffset;
use cosmic::iced::{Alignment, Length};
use cosmic::widget::{self, Id, button, column, row};
use cosmic::{Element, Task, theme};

use super::people::{self, Suggestion};
use crate::ui::{rows, style};
use crate::{fl, launch};

/// The height of a line: a name over an address, with room around them.
fn row_height() -> f32 {
    38.0 + 2.0 * f32::from(theme::spacing().space_xxxs)
}
/// The most lines in sight at once, however high the window is.
const MOST: usize = 10;
/// The height of the search field and the space under it.
fn search_height() -> f32 {
    let sp = theme::spacing();
    f32::from(sp.space_l + sp.space_xxs)
}
/// The height of the line and the button under the list.
fn foot_height() -> f32 {
    let sp = theme::spacing();
    f32::from(sp.space_l + 2 * sp.space_xxs) + 1.0
}

#[derive(Clone, Debug)]
pub enum Message {
    Query(String),
    Scrolled(f32),
    /// The chosen line moves by this many; by a page where `true`.
    Step(isize, bool),
    Pick(usize),
    Enter,
    OpenContacts,
    Close,
}

pub struct List {
    query: String,
    found: Vec<Suggestion>,
    chosen: usize,
    scrolled: f32,
    /// The height of the lines in sight.
    height: f32,
    /// The words that start Contacts, when it is installed.
    contacts: Option<Vec<String>>,
    search: Id,
    scroll: Id,
}

/// The word for an address's label; a person's own word stays as it is.
fn label_words(label: &str) -> String {
    match label {
        "home" => fl!("envelope-label-home"),
        "work" => fl!("envelope-label-work"),
        "other" => fl!("envelope-label-other"),
        own => own.to_owned(),
    }
}

/// A person at an address, in the list under To and in this one.
pub fn line<'a, M: Clone + 'static>(
    suggestion: &Suggestion,
    chosen: bool,
    height: Length,
    on_press: M,
) -> Element<'a, M> {
    let sp = theme::spacing();
    let mut lines = suggestion.address.lines();
    let name = lines.next().unwrap_or_default().to_owned();
    let rest = lines.collect::<Vec<_>>().join(", ");
    let mut head = row::with_capacity(2)
        .push(style::line(widget::text::body(name)).width(Length::Fill))
        .spacing(sp.space_xxs)
        .align_y(Alignment::Center);
    if let Some(label) = &suggestion.label {
        head = head.push(style::caption(label_words(label), style::muted));
    }
    let text = column::with_capacity(2)
        .push(head)
        .push(style::line(style::caption(rest, style::muted)));
    let inside = style::row(text, chosen, false)
        .padding([sp.space_xxxs, sp.space_xxs])
        .width(Length::Fill)
        .height(height)
        .align_y(Alignment::Center);
    button::custom(inside)
        .class(theme::Button::MenuItem)
        .width(Length::Fill)
        .padding(0)
        .on_press(on_press)
        .into()
}

impl List {
    /// The list as it opens, `room` high at most for the whole of it.
    pub fn new(people: &Directory, sender: Option<&str>, room: f32) -> List {
        let mut list = List {
            query: String::new(),
            found: Vec::new(),
            chosen: 0,
            scrolled: 0.0,
            height: 0.0,
            contacts: launch::contacts_command(),
            search: Id::unique(),
            scroll: Id::unique(),
        };
        list.read(people, sender, room);
        list
    }

    /// Gives the search field the keyboard.
    pub fn focus<M: 'static>(&self) -> Task<M> {
        widget::text_input::focus(self.search.clone())
    }

    /// Nobody has an address, so there is nothing to search.
    fn nobody(&self) -> bool {
        self.query.is_empty() && self.found.is_empty()
    }

    fn read(&mut self, people: &Directory, sender: Option<&str>, room: f32) {
        self.found = people::everyone(people, &self.query, sender);
        self.fit(room);
    }

    /// Sets the height of the lines for a list `room` high.
    pub fn fit(&mut self, room: f32) {
        let row = row_height();
        let foot = if self.contacts.is_some() {
            foot_height()
        } else {
            0.0
        };
        let most = row * self.found.len().min(MOST) as f32;
        let fit = ((room - search_height() - foot) / row).floor().max(1.0) * row;
        self.height = most.min(fit);
    }

    /// The books have changed: the same person stays chosen. Returns whether the search field
    /// has just appeared.
    pub fn people_changed(&mut self, people: &Directory, sender: Option<&str>, room: f32) -> bool {
        let was_nobody = self.nobody();
        let chosen = self.found.get(self.chosen).cloned();
        self.read(people, sender, room);
        let at = chosen.and_then(|c| self.found.iter().position(|s| *s == c));
        self.chosen = at.unwrap_or(0);
        was_nobody && !self.nobody()
    }

    pub fn search<M: 'static>(
        &mut self,
        query: String,
        people: &Directory,
        sender: Option<&str>,
        room: f32,
    ) -> Task<M> {
        self.query = query;
        self.read(people, sender, room);
        self.chosen = 0;
        self.scroll_to(0.0)
    }

    pub fn scrolled(&mut self, to: f32) {
        self.scrolled = to;
    }

    fn scroll_to<M: 'static>(&mut self, to: f32) -> Task<M> {
        self.scrolled = to;
        cosmic::iced::widget::operation::scroll_to(
            self.scroll.clone(),
            AbsoluteOffset {
                x: None,
                y: Some(to),
            },
        )
    }

    pub fn step<M: 'static>(&mut self, by: isize, page: bool) -> Task<M> {
        let Some(last) = self.found.len().checked_sub(1) else {
            return Task::none();
        };
        let by = if page {
            by * ((self.height / row_height()) as isize).max(1)
        } else {
            by
        };
        self.chosen = self.chosen.saturating_add_signed(by).min(last);
        let row = row_height();
        let top = self.chosen as f32 * row;
        let delta = rows::into_view_of(top, row, self.scrolled, self.height);
        if delta == 0.0 {
            return Task::none();
        }
        self.scroll_to(self.scrolled + delta)
    }

    /// The line at `at`, or the chosen one.
    pub fn picked(&self, at: Option<usize>) -> Option<&Suggestion> {
        self.found.get(at.unwrap_or(self.chosen))
    }

    /// The words that start Contacts.
    pub fn contacts(&self) -> Option<&[String]> {
        self.contacts.as_deref()
    }

    fn lines(&self) -> Element<'_, Message> {
        let count = self.found.len();
        let row = row_height();
        let first = ((self.scrolled / row) as usize).min(count.saturating_sub(1));
        let after = (first + (self.height / row).ceil() as usize + 1).min(count);
        let mut lines = column::with_capacity(after - first + 2)
            .push(widget::Space::new().height(Length::Fixed(first as f32 * row)));
        for (at, found) in self.found.iter().enumerate().take(after).skip(first) {
            lines = lines.push(line(
                found,
                at == self.chosen,
                Length::Fixed(row),
                Message::Pick(at),
            ));
        }
        lines =
            lines.push(widget::Space::new().height(Length::Fixed((count - after) as f32 * row)));
        let right = theme::spacing().space_xs;
        widget::scrollable(widget::container(lines).padding([0, right, 0, 0]))
            .id(self.scroll.clone())
            .on_scroll(|view| Message::Scrolled(view.absolute_offset().y))
            .height(Length::Fixed(self.height))
            .into()
    }

    pub fn view(&self, width: f32) -> Element<'_, Message> {
        let sp = theme::spacing();
        let mut list = column::with_capacity(4).spacing(sp.space_xxs);
        let said = |words| {
            widget::container(style::body(words, style::muted))
                .center_x(Length::Fill)
                .padding([sp.space_xxs, 0])
        };
        if self.nobody() {
            list = list.push(said(fl!("envelope-contacts-none")));
        } else {
            let search = widget::search_input(fl!("envelope-contacts-search"), &self.query)
                .id(self.search.clone())
                .on_input(Message::Query)
                .width(Length::Fill);
            list = list.push(search);
            list = list.push(if self.found.is_empty() {
                said(fl!("envelope-contacts-no-matches")).into()
            } else {
                self.lines()
            });
        }
        if self.contacts.is_some() {
            let open = button::custom(
                widget::container(widget::text::body(fl!("envelope-contacts-open")))
                    .center_x(Length::Fill)
                    .center_y(Length::Fill),
            )
            .class(theme::Button::Standard)
            .padding(0)
            .width(Length::Fill)
            .height(Length::Fixed(f32::from(sp.space_l)))
            .on_press(Message::OpenContacts);
            list = list.push(style::divider()).push(open);
        }
        widget::container(list)
            .padding(sp.space_xs)
            .width(Length::Fixed(width))
            .class(theme::Container::Dropdown)
            .into()
    }
}

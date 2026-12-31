//! How the Add printer and Setup pages look, and the question before a printer is removed.

use cosmic::iced::{Alignment, Length};
use cosmic::widget::{self, Id, button, column, popover, row};
use cosmic::{Element, theme};
use cosmic_ext_parts::named;
use pressman_core::words::PrinterStatus;
use pressman_core::{
    Choice, Connection, Finding, Found, LookupError, Printer, ServerSearch, Setup, printer_controls,
};

use super::app::{App, Message};
use super::setting::{ADDRESS_FIELD, CANCEL_BUTTON, NAME_FIELD, SetupMessage as M, choice_id};
use super::{drawer, style};
use crate::setup::{self, AddPage, Field, Refused};
use crate::setup_worker::Refusal;
use crate::words::printer_status;
use crate::{fl, format, icons};

/// The widest a page of settings gets.
const PAGE: f32 = 800.0;
const FIELD: f32 = 260.0;
const FOUND_PICTURE: f32 = 56.0;
const SETUP_PICTURE: f32 = 64.0;
const CHOICES: f32 = 190.0;

fn send(message: M) -> Message {
    Message::Setup(message)
}

fn scrolled<'a>(
    id: &'static str,
    content: widget::Column<'a, Message, cosmic::Theme>,
) -> Element<'a, Message> {
    let sp = theme::spacing();
    let content = widget::container(content.max_width(PAGE))
        .center_x(Length::Fill)
        // The scrollbar lies over the right edge.
        .padding([sp.space_xxs, sp.space_s, sp.space_s, 0]);
    widget::scrollable(content)
        .id(Id::new(id))
        .height(Length::Fill)
        .width(Length::Fill)
        .into()
}

fn heading<'a>(words: String) -> Element<'a, Message> {
    widget::text::heading(words).into()
}

/// The line that says something was refused.
fn refusal<'a>(words: String) -> Element<'a, Message> {
    style::body(words, style::warning).into()
}

fn refused_words(why: Refusal, administrator: impl FnOnce() -> String) -> String {
    match why {
        Refusal::NotAllowed => administrator(),
        Refusal::NoAnswer => fl!("error-server"),
        Refusal::NotYet => fl!("still-adding"),
        _ => fl!("error-other"),
    }
}

fn add_words(why: Refusal, name: &str) -> String {
    match why {
        Refusal::NeedsDriver => fl!("needs-driver"),
        Refusal::NoAnswer => fl!("add-no-answer"),
        Refusal::NotAllowed => fl!("admin-add"),
        Refusal::NotYet => fl!("add-not-yet"),
        Refusal::Printing => fl!("is-printing", name = name),
        Refusal::Other => fl!("add-failed"),
    }
}

/// How a found printer is reached and what it can do.
fn found_line(found: &Found) -> String {
    let how = match &found.connection {
        Connection::Network => fl!("found-network"),
        Connection::Usb => fl!("found-usb"),
        Connection::Shared { host } if host.is_empty() => fl!("found-shared"),
        Connection::Shared { host } => fl!("found-shared-by", host = host.as_str()),
    };
    let can: Vec<String> = [
        (found.color, fl!("can-color")),
        (found.two_sided, fl!("can-two-sided")),
        (found.scans, fl!("can-scan")),
    ]
    .into_iter()
    .filter(|(yes, _)| *yes == Some(true))
    .map(|(_, words)| words)
    .collect();
    if can.is_empty() {
        how
    } else {
        fl!("found-line", how = how, what = can.join(", "))
    }
}

fn spinner<'a>() -> Element<'a, Message> {
    widget::indeterminate_circular().size(14.0).into()
}

/// The picture of a printer the search found.
fn found_picture<'a>(found: &Found) -> Element<'a, Message> {
    let (kind, machine) = found.sort();
    icons::picture(kind, &machine, FOUND_PICTURE, None)
        .unwrap_or_else(|| style::disc(icons::printer_sign()))
}

/// A printer that can be added: its name, one line about it, and the button.
fn found_row<'a>(
    app: &'a App,
    found: &Found,
    line: String,
    suggested: bool,
    add: M,
) -> Element<'a, Message> {
    let sp = theme::spacing();
    let adding = app.setting.adding.contains_key(&found.id);
    let failed = app.setting.failed.get(&found.id).copied();
    let needs_driver = found.needs_driver || failed == Some(Refusal::NeedsDriver);
    let (line, color): (String, style::TextStyle) = match failed {
        _ if needs_driver => (fl!("needs-driver"), style::muted),
        Some(why) => (add_words(why, &found.name), style::warning),
        None => (line, style::muted),
    };
    let caption = widget::tooltip(
        style::line(style::caption(line.clone(), color)),
        widget::text::body(line),
        widget::tooltip::Position::Bottom,
    );
    let names = column::with_capacity(2)
        .push(style::line(widget::text::heading(found.name.clone())))
        .push(caption)
        .width(Length::Fill);
    let mut whole = row::with_capacity(3)
        .spacing(sp.space_s)
        .align_y(Alignment::Center)
        .push(found_picture(found))
        .push(names);
    if adding {
        whole = whole.push(
            row::with_capacity(2)
                .spacing(sp.space_xxs)
                .align_y(Alignment::Center)
                .push(spinner())
                .push(style::body(fl!("adding"), style::muted)),
        );
    } else if !needs_driver && failed != Some(Refusal::NotYet) {
        let words = fl!("add");
        let press = send(add);
        let add = if suggested {
            button::suggested(words)
        } else {
            button::standard(words)
        };
        whole = whole.push(add.on_press(press));
    }
    widget::container(whole)
        .height(Length::Fixed(FOUND_PICTURE + f32::from(sp.space_xxxs)))
        .align_y(Alignment::Center)
        .padding([0, sp.space_s])
        .into()
}

fn found_list<'a>(app: &'a App, page: &'a AddPage) -> Element<'a, Message> {
    let sp = theme::spacing();
    let mut list = column::with_capacity(page.found.len() * 2);
    let mut suggested = false;
    for (at, found) in page.found.iter().enumerate() {
        if at > 0 {
            list = list.push(widget::container(style::divider()).padding([0, sp.space_s]));
        }
        let first = !suggested && !found.needs_driver;
        suggested |= first;
        list = list.push(found_row(
            app,
            found,
            found_line(found),
            first,
            M::Add(found.id.clone()),
        ));
    }
    style::card(list)
        .padding([sp.space_xxxs, 0])
        .width(Length::Fill)
        .into()
}

fn title_block<'a>(
    title: String,
    back: Option<M>,
    under: Element<'a, Message>,
) -> widget::Column<'a, Message, cosmic::Theme> {
    let sp = theme::spacing();
    let mut head = row::with_capacity(2)
        .spacing(sp.space_xxs)
        .align_y(Alignment::Center);
    if let Some(back) = back {
        head = head.push(
            button::icon(widget::icon::from_name("go-previous-symbolic").size(16))
                .name(fl!("back"))
                .tooltip(fl!("back"))
                .on_press(send(back)),
        );
    }
    head = head.push(widget::text::title4(title));
    column::with_capacity(2)
        .push(head)
        .push(widget::container(under).height(Length::Fixed(20.0)))
}

fn found_page<'a>(app: &'a App, page: &'a AddPage) -> Element<'a, Message> {
    let sp = theme::spacing();
    let under: Element<'a, Message> = if page.finished.is_none() {
        let words = if page.long && page.found.is_empty() {
            fl!("still-looking")
        } else {
            fl!("looking")
        };
        row::with_capacity(2)
            .spacing(sp.space_xxs)
            .align_y(Alignment::Center)
            .push(spinner())
            .push(style::caption(words, style::muted))
            .into()
    } else {
        widget::Space::new().into()
    };
    let mut all = column::with_capacity(5)
        .spacing(sp.space_xs)
        .push(title_block(fl!("add-printer-title"), None, under));
    if !page.found.is_empty() {
        all = all.push(found_list(app, page));
    } else if page.long || page.finished.is_some() {
        let words = if page.finished.is_some() {
            fl!("none-found")
        } else {
            fl!("none-found-yet")
        };
        let card = column::with_capacity(3)
            .push(widget::text::heading(words))
            .push(style::body(fl!("none-found-on"), style::muted))
            .push(style::body(fl!("none-found-cable"), style::muted));
        all = all.push(
            style::card(card)
                .padding([sp.space_xs, sp.space_s])
                .width(Length::Fill),
        );
    }
    match page.finished {
        Some(ServerSearch::NotAllowed) => all = all.push(refusal(fl!("admin-search"))),
        Some(ServerSearch::Failed) => all = all.push(refusal(fl!("search-failed"))),
        _ => {}
    }
    if page.finished.is_some() {
        all = all.push(button::standard(fl!("search-again")).on_press(send(M::SearchAgain)));
    }
    let by_address = widget::settings::item::builder(fl!("know-address"))
        .control(button::standard(fl!("enter-address-button")).on_press(send(M::EnterAddress)));
    all = all.push(
        column::with_capacity(2)
            .spacing(sp.space_xxs)
            .push(heading(fl!("not-listed")))
            .push(widget::settings::section().add(by_address)),
    );
    scrolled("add-page", all)
}

fn lookup_words(error: LookupError) -> String {
    match error {
        LookupError::NotAnAddress => fl!("address-not-one"),
        LookupError::NoAnswer => fl!("address-no-answer"),
        LookupError::NotAPrinter => fl!("address-no-printer"),
        LookupError::SignIn => fl!("address-sign-in"),
    }
}

fn address_page<'a>(app: &'a App, page: &'a AddPage) -> Element<'a, Message> {
    let sp = theme::spacing();
    let under = style::caption(fl!("address-where"), style::muted);
    let field = widget::text_input("", page.lookup.text.as_str())
        .id(Id::new(ADDRESS_FIELD))
        .on_input(|text| send(M::Address(text)))
        .on_submit(|_| send(M::AddressEntered))
        .width(Length::Fill);
    let field = widget::container(named::alone(field))
        .max_width(FIELD)
        .width(Length::Fill)
        .align_x(Alignment::End);
    let field = widget::settings::item_row(vec![
        widget::text::body(fl!("field-address")).into(),
        field.into(),
    ]);
    let mut all = column::with_capacity(3)
        .spacing(sp.space_xs)
        .push(title_block(
            fl!("enter-address-title"),
            Some(M::BackToFound),
            under.into(),
        ))
        .push(widget::settings::section().add(field));
    let answer: Option<Element<'a, Message>> = match &page.lookup.answer {
        Some(Ok(found)) => {
            let line = fl!("found-at", address = page.lookup.text.trim());
            let shown = if found.queue.is_some() {
                let names = column::with_capacity(2)
                    .push(style::line(widget::text::heading(found.name.clone())))
                    .push(style::caption(fl!("already-added"), style::muted));
                row::with_capacity(2)
                    .spacing(sp.space_s)
                    .align_y(Alignment::Center)
                    .padding(sp.space_s)
                    .push(found_picture(found))
                    .push(names)
                    .into()
            } else {
                found_row(app, found, line, true, M::AddAtAddress)
            };
            Some(
                style::card(shown)
                    .padding([sp.space_xxxs, 0])
                    .width(Length::Fill)
                    .into(),
            )
        }
        Some(Err(e)) => Some(refusal(lookup_words(*e))),
        None if page.lookup.looking => Some(
            row::with_capacity(2)
                .spacing(sp.space_xxs)
                .align_y(Alignment::Center)
                .push(spinner())
                .push(style::caption(fl!("looking-at-address"), style::muted))
                .into(),
        ),
        None => None,
    };
    all = all.push_maybe(answer);
    scrolled("address-page", all)
}

pub fn add_page(app: &App) -> Element<'_, Message> {
    match &app.setting.add {
        Some(page) if page.by_address => address_page(app, page),
        Some(page) => found_page(app, page),
        None => widget::Space::new()
            .width(Length::Fill)
            .height(Length::Fill)
            .into(),
    }
}

/// A button that shows the value set and opens the menu of the others.
fn chooser<'a>(app: &'a App, field: Field, now: String) -> Element<'a, Message> {
    let sp = theme::spacing();
    let content = row::with_capacity(2)
        .spacing(sp.space_xxs)
        .align_y(Alignment::Center)
        .push(widget::text::body(now.clone()))
        .push(
            widget::icon(
                widget::icon::from_name("pan-down-symbolic")
                    .size(16)
                    .handle(),
            )
            .size(16),
        );
    let open = button::custom(content)
        .class(theme::Button::Icon)
        .name(now)
        .padding([style::line_padding(), f32::from(sp.space_xs)])
        .on_press(send(M::Choose(field)));
    let mut drop = popover(open);
    if app.setting.choosing.is_some_and(|(f, _)| f == field) {
        let mut list = column::with_capacity(8).padding(sp.space_xxs);
        for (at, (words, choice, set)) in app.choices(field).into_iter().enumerate() {
            let mark: Element<'a, Message> = if set {
                widget::icon(
                    widget::icon::from_name("object-select-symbolic")
                        .size(16)
                        .handle(),
                )
                .size(16)
                .into()
            } else {
                widget::space::horizontal().width(16.0).into()
            };
            let content = row::with_capacity(2)
                .spacing(sp.space_xxs)
                .align_y(Alignment::Center)
                .push(mark)
                .push(widget::text::body(words.clone()).width(Length::Fill));
            let entry = button::custom(content)
                .class(theme::Button::MenuItem)
                .id(choice_id(at))
                .name(words)
                .width(Length::Fill)
                .padding([style::line_padding(), f32::from(sp.space_xs)])
                .on_press(send(M::Pick(choice)));
            list = list.push(named::alone(entry));
        }
        let menu = widget::container(widget::scrollable(list))
            .max_height(320.0)
            .width(Length::Fixed(CHOICES))
            .class(theme::Container::Dropdown);
        // A press between the entries is the menu's, and does not close it.
        drop = drop
            .popup(widget::mouse_area(menu).on_press(send(M::Nothing)))
            .position(popover::Position::Bottom)
            .on_close(send(M::CloseChoice));
    }
    drop.into()
}

fn setting_row<'a>(
    title: String,
    control: impl Into<Element<'a, Message>>,
) -> Element<'a, Message> {
    widget::settings::item_row(vec![
        widget::text::body(title).width(Length::Fill).into(),
        control.into(),
    ])
    .into()
}

fn choices_section<'a>(app: &'a App, now: &'a Setup) -> Element<'a, Message> {
    let sp = theme::spacing();
    let name: Element<'a, Message> = match &app.setting.name {
        Some(edit) if edit.queue == now.queue => {
            let field = widget::text_input("", edit.text.as_str())
                .id(Id::new(NAME_FIELD))
                .on_input(|text| send(M::Name(text)))
                .on_submit(|_| send(M::NameDone))
                .on_unfocus(send(M::NameLeft))
                .width(Length::Fixed(if app.form().compact {
                    200.0
                } else {
                    FIELD
                }));
            named::alone(field)
        }
        _ => {
            let shown = style::line(widget::text::body(now.name.clone()));
            button::custom(shown)
                .class(theme::Button::Icon)
                .name(now.name.clone())
                .padding([style::line_padding(), f32::from(sp.space_xs)])
                .on_press(send(M::NameStart))
                .into()
        }
    };
    let mut section = widget::settings::section().add(setting_row(fl!("name"), name));
    let toggle = widget::toggler(now.is_default).on_toggle(|_| send(M::MakeDefault));
    let toggle = button::custom(toggle)
        .class(theme::Button::Icon)
        .name(fl!("default-printer"))
        .padding(sp.space_xxxs)
        .on_press(send(M::MakeDefault));
    section = section.add(setting_row(fl!("default-printer"), toggle));
    let papers = setup::papers(now);
    if papers.len() > 1
        && let Some(paper) = &now.paper
    {
        let words = setup::paper_words(paper);
        section = section.add(setting_row(
            fl!("paper-size"),
            chooser(app, Field::Paper, words),
        ));
    }
    let types = setup::paper_types(now);
    if types.len() > 1
        && let Some(set) = types.iter().find(|t| Some(&t.0) == now.paper_type.as_ref())
    {
        let words = set.1.clone();
        section = section.add(setting_row(
            fl!("paper-type"),
            chooser(app, Field::PaperType, words),
        ));
    }
    if now.quality_choices.len() > 1
        && let Some(quality) = now.quality
    {
        section = section.add(setting_row(
            fl!("quality"),
            chooser(app, Field::Quality, setup::quality_words(quality)),
        ));
    }
    if !now.borderless_papers.is_empty() {
        let can = now
            .paper
            .as_ref()
            .is_some_and(|p| now.borderless_papers.contains(p));
        let on = can && now.borderless;
        let press = send(M::Pick(Choice::Borderless(!on)));
        let toggle = widget::toggler(on);
        let toggle = if can {
            toggle.on_toggle(move |on| send(M::Pick(Choice::Borderless(on))))
        } else {
            toggle
        };
        let toggle = button::custom(toggle)
            .class(theme::Button::Icon)
            .name(fl!("borderless"))
            .padding(sp.space_xxxs)
            .on_press_maybe(can.then_some(press));
        section = section.add(setting_row(fl!("borderless"), toggle));
    }
    if now.color_choices.len() > 1
        && let Some(color) = now.color
    {
        section = section.add(setting_row(
            fl!("ink"),
            chooser(app, Field::Color, setup::color_words(color)),
        ));
    }
    if now.sides_choices.len() > 1
        && let Some(sides) = now.sides
    {
        section = section.add(setting_row(
            fl!("print-on"),
            chooser(app, Field::Sides, setup::sides_words(sides)),
        ));
    }
    let trays = setup::trays(now);
    if trays.len() > 1
        && let Some(set) = trays.iter().find(|t| Some(&t.0) == now.tray.as_ref())
    {
        let words = set.1.clone();
        section = section.add(setting_row(
            fl!("paper-tray"),
            chooser(app, Field::Tray, words),
        ));
    }
    section.into()
}

fn inks<'a>(app: &'a App, printer: &'a Printer) -> Element<'a, Message> {
    let sp = theme::spacing();
    let across = if app.form().compact { 2 } else { 4 };
    let mut grid = column::with_capacity(2).spacing(sp.space_s);
    for some in printer.supplies.chunks(across) {
        let mut line = row::with_capacity(across).spacing(sp.space_s);
        for one in some {
            line = line.push(widget::container(drawer::supply(one)).width(Length::Fill));
        }
        for _ in some.len()..across {
            line = line.push(widget::space::horizontal().width(Length::Fill));
        }
        grid = grid.push(line);
    }
    column::with_capacity(2)
        .spacing(sp.space_xxs)
        .push(heading(fl!("ink-levels")))
        .push(
            widget::settings::section().add(widget::settings::item_row(vec![
                grid.width(Length::Fill).into(),
            ])),
        )
        .into()
}

/// An amber line about something that looks wrong, with the button that puts it right.
fn fix<'a>(words: String, button_words: String, press: M) -> Element<'a, Message> {
    let sp = theme::spacing();
    let line = row::with_capacity(3)
        .spacing(sp.space_xs)
        .align_y(Alignment::Center)
        .push(style::sign(icons::warning(), true))
        .push(widget::text::body(words).width(Length::Fill))
        .push(button::standard(button_words).on_press(send(press)));
    style::amber(line)
        .padding([sp.space_xxs, sp.space_xxs, sp.space_xxs, sp.space_s])
        .into()
}

fn fixes<'a>(app: &'a App, printer: &'a Printer) -> Vec<Element<'a, Message>> {
    let mut all = Vec::new();
    for finding in &app.setting.overview.findings {
        match finding {
            Finding::Paper {
                queue,
                paper,
                region,
            } if *queue == printer.name => {
                let (set, used) = (format::paper(paper), format::paper(region));
                all.push(fix(
                    fl!("finding-paper", paper = set, region = used.clone()),
                    fl!("use-paper", paper = used),
                    M::UsePaper(region.clone()),
                ));
            }
            Finding::Another {
                queue,
                printer: other,
            } if *queue == printer.name => {
                all.push(fix(
                    fl!("finding-another", printer = other.as_str()),
                    fl!("add-printer-title"),
                    M::OpenAdd,
                ));
            }
            Finding::Twice { queue, .. } if *queue == printer.name => {
                all.push(fix(fl!("finding-twice"), fl!("keep-one"), M::KeepOne));
            }
            _ => {}
        }
    }
    all
}

pub fn setup_page<'a>(app: &'a App, printer: &'a Printer) -> Element<'a, Message> {
    let sp = theme::spacing();
    let status = PrinterStatus::of(printer);
    let trouble = matches!(status, PrinterStatus::Trouble(_));
    let names = column::with_capacity(2)
        .push(style::line(widget::text::title4(printer.title.as_str())))
        .push(style::line(style::caption(
            printer_status(status),
            if trouble {
                style::warning
            } else {
                style::muted
            },
        )))
        .width(Length::Fill);
    let mut strip = row::with_capacity(3)
        .spacing(sp.space_xs)
        .align_y(Alignment::Center)
        .push(
            app.picture_of(printer, SETUP_PICTURE)
                .unwrap_or_else(|| style::circle(icons::printer(status, printer.kind), trouble)),
        )
        .push(names);
    let test = (!printer.no_pdf)
        .then(|| button::standard(fl!("print-test-page")).on_press(Message::PrintTestPage));
    let resume = printer_controls(printer).resume.then(|| {
        // Resuming helps only once the printer is back.
        let look = if status == PrinterStatus::NotConnected {
            button::standard
        } else {
            button::suggested
        };
        look(fl!("resume")).on_press(Message::Resume)
    });
    let buttons = (test.is_some() || resume.is_some()).then(|| {
        row::with_capacity(2)
            .spacing(sp.space_xs)
            .push_maybe(resume)
            .push_maybe(test)
    });
    // Beside the buttons a narrow window has no room for the name.
    let (beside_name, below) = if app.form().compact {
        (None, buttons)
    } else {
        (buttons, None)
    };
    strip = strip.push_maybe(beside_name);
    let mut all = column::with_capacity(9).spacing(sp.space_xs).push(
        widget::container(strip)
            .height(Length::Fixed(48.0))
            .align_y(Alignment::Center),
    );
    all = all.push_maybe(below);
    all = all.extend(fixes(app, printer));
    all = all.push_maybe(app.refused(Refused::Change).map(|why| {
        let words = match (&app.setting.unchanged, why) {
            (Some(what), Refusal::Other) => fl!("not-changed", what = what.as_str()),
            (_, Refusal::Printing) => fl!("is-printing", name = printer.title.as_str()),
            _ => refused_words(why, || fl!("admin-change")),
        };
        refusal(words)
    }));
    let now = app.shown_setup();
    if let Some(now) = now {
        all = all.push(choices_section(app, now));
    }
    all = all.push_maybe(
        app.refused(Refused::Name)
            .map(|why| refusal(refused_words(why, || fl!("admin-rename")))),
    );
    if app.setting.for_me {
        all = all.push(style::caption(fl!("saved-for-you"), style::muted));
    }
    if !printer.supplies.is_empty() {
        all = all.push(inks(app, printer));
    }
    let web = app
        .setting
        .web
        .as_ref()
        .filter(|(queue, _)| *queue == printer.name)
        .and_then(|(_, url)| url.clone());
    let mut foot = row::with_capacity(3)
        .spacing(sp.space_xs)
        .align_y(Alignment::Center);
    if let Some(url) = web {
        foot = foot.push(button::standard(fl!("more-in-browser")).on_press(Message::Link(url)));
    }
    foot = foot
        .push(widget::space::horizontal().width(Length::Fill))
        // CUPS 2.4 crashes when a queue is removed while it is being added.
        .push(
            button::standard(fl!("remove")).on_press_maybe(
                (!app
                    .setting
                    .adding
                    .values()
                    .any(|a| printer.address.as_ref() == Some(a)))
                .then(|| send(M::Remove)),
            ),
        );
    all = all.push(foot);
    all = all.push_maybe(
        app.refused(Refused::Remove)
            .map(|why| refusal(refused_words(why, || fl!("admin-remove")))),
    );
    scrolled("setup-page", all)
}

/// "Remove NAME?"
pub fn question(app: &App) -> Option<Element<'_, Message>> {
    let removal = app.setting.removal.as_ref()?;
    let mut lines = Vec::with_capacity(3);
    if let Some((_, keep)) = &removal.keep {
        lines.push(fl!("remove-keeps", name = keep.as_str()));
    }
    if removal.waiting > 0 {
        lines.push(fl!("remove-waiting", count = removal.waiting));
    }
    if removal.automatic {
        lines.push(fl!("remove-returns"));
    }
    let cancel = button::standard(fl!("cancel"))
        .id(Id::new(CANCEL_BUTTON))
        .on_press(send(M::RemoveCancel));
    let mut dialog = widget::dialog()
        .title(fl!("remove-title", name = removal.name.as_str()))
        .primary_action(button::destructive(fl!("remove-now")).on_press(send(M::RemoveNow)))
        .secondary_action(named::alone(cancel));
    if !lines.is_empty() {
        dialog = dialog.body(lines.join("\n"));
    }
    Some(dialog.into())
}

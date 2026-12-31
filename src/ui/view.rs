//! The header, the sidebar, the page around the list, and the drawers.

use cosmic::iced::{Alignment, Length};
use cosmic::widget::menu::{self, Item};
use cosmic::widget::{self, button, column, row};
use cosmic::{Element, theme};
use cosmic_ext_parts::{empty, sidebar as parts};
use pressman_core::words::{PrinterStatus, Trouble, printer_says, told_apart};
use pressman_core::{Finding, JobState, Printer, printer_controls};

use crate::words::printer_status;

use super::app::{App, MenuAction, Message};
use super::setting::SetupMessage;
use super::{rows, setting_view, style};
use crate::keys::{self, Command};
use crate::model::{Link, Tab};
use crate::{fl, icons};

/// Wide enough for "Resume" and "Pause", so that the button stays put.
const PAUSE: f32 = 112.0;
const MENU: f32 = 230.0;

/// The Queue, Finished and Setup switch.
fn tabs(app: &App) -> Element<'_, Message> {
    let tabs = widget::segmented_control::horizontal(&app.tabs).on_activate(Message::Tab);
    // Each of the three has the theme's padding around its words.
    let width = 300.0 + f32::from(10 * theme::spacing().space_s.saturating_sub(16));
    widget::container(tabs).width(Length::Fixed(width)).into()
}

pub fn header_center(app: &App) -> Vec<Element<'_, Message>> {
    if app.model.printer().is_none() || app.adding_printers() || app.form().tight {
        return Vec::new();
    }
    vec![tabs(app)]
}

pub fn header_start(app: &App) -> Vec<Element<'_, Message>> {
    let item = |command: Command, enabled: bool| {
        if enabled {
            Item::Button(command.words(), None, MenuAction(command))
        } else {
            Item::ButtonDisabled(command.words(), None, MenuAction(command))
        }
    };
    let resumes = app
        .model
        .printer()
        .is_some_and(|p| printer_controls(p).resume);
    let pause = if resumes {
        fl!("resume-printer")
    } else {
        fl!("pause-printer")
    };
    let pause = if app.enabled(Command::PauseResume) {
        Item::Button(pause, None, MenuAction(Command::PauseResume))
    } else {
        Item::ButtonDisabled(pause, None, MenuAction(Command::PauseResume))
    };
    let file = vec![
        item(Command::AddPrinter, app.enabled(Command::AddPrinter)),
        Item::Divider,
        item(Command::PrintEnvelope, true),
        pause,
        Item::Divider,
        item(Command::Quit, true),
    ];
    let act = |command: Command| item(command, app.enabled(command));
    let mut edit = vec![
        act(Command::Undo),
        Item::Divider,
        item(Command::SelectAll, !app.model.rows.is_empty()),
        Item::Divider,
        act(Command::PrintNext),
        act(Command::MoveUp),
        act(Command::MoveDown),
        Item::Divider,
        act(Command::HoldRelease),
        act(Command::Delete),
        act(Command::PrintAgain),
        Item::Divider,
        act(Command::Preview),
        act(Command::Open),
    ];
    // With one printer there is nowhere to move a job to.
    let others = app.model.others();
    if !others.is_empty() {
        let to = others
            .iter()
            .map(|&(at, printer)| {
                let words = full_name(&app.model.printers, printer);
                let command = MenuAction(Command::MoveTo(at));
                if app.enabled(Command::MoveTo(at)) {
                    Item::Button(words, None, command)
                } else {
                    Item::ButtonDisabled(words, None, command)
                }
            })
            .collect();
        let after = edit
            .iter()
            .position(|i| matches!(i, Item::Button(_, _, a) | Item::ButtonDisabled(_, _, a) if a.0 == Command::MoveDown));
        if let Some(at) = after {
            edit.insert(at + 1, Item::Folder(fl!("move-to"), to));
        }
    }
    let view = vec![
        item(Command::ShowQueue, true),
        item(Command::ShowFinished, true),
        item(Command::ShowSetup, app.enabled(Command::ShowSetup)),
        act(Command::NextPrinter),
        Item::Divider,
        item(Command::Info, app.enabled(Command::Info)),
        Item::Divider,
        item(Command::Settings, true),
        item(Command::Shortcuts, true),
        Item::Divider,
        item(Command::About, true),
    ];
    let bar = widget::responsive_menu_bar()
        .item_width(menu::ItemWidth::Uniform(280))
        // Dividers take their own height, not a whole row.
        .item_height(menu::ItemHeight::Dynamic(40));
    let bar = bar.into_element(
        app.core_ref(),
        &app.menu_keys,
        app.menus.id(),
        Message::Surface,
        vec![
            (fl!("menu-file"), file),
            (fl!("menu-edit"), edit),
            (fl!("menu-view"), view),
        ],
    );
    vec![bar]
}

/// How wide a printer's picture is in the list.
const PICTURE: f32 = 48.0;

fn status_style(status: PrinterStatus) -> style::TextStyle {
    match status {
        PrinterStatus::Trouble(_) => style::warning,
        _ => style::muted,
    }
}

/// Under a printer's name: what tells it from another, its state, and what is to know about it.
fn side_line(app: &App, printer: &Printer, status: PrinterStatus) -> (String, bool) {
    let overview = &app.setting.overview;
    let mut twice = false;
    let mut look = false;
    for finding in &overview.findings {
        match finding {
            Finding::Twice { queue, .. } if *queue == printer.name => twice = true,
            Finding::Paper { queue, .. } | Finding::Another { queue, .. }
                if *queue == printer.name =>
            {
                look = true;
            }
            _ => {}
        }
    }
    match status {
        PrinterStatus::Trouble(_) => return (printer_status(status), true),
        PrinterStatus::NotConnected => return (printer_status(status), false),
        _ => {}
    }
    // Of a printer set up twice, the one that would go says so.
    let goes = twice
        && app
            .twins(&printer.name)
            .is_some_and(|(keep, _)| keep != printer.name);
    if look || (twice && !goes) {
        return (fl!("needs-a-look"), true);
    }
    if goes {
        return (fl!("same-printer"), false);
    }
    let state = printer_status(status);
    let default = overview.default.as_deref() == Some(printer.name.as_str());
    if default && app.model.printers.len() > 1 {
        (fl!("status-default", status = state), false)
    } else {
        (state, false)
    }
}

fn sidebar(app: &App) -> Element<'_, Message> {
    let sp = theme::spacing();
    let form = app.form();
    let adding = app.adding_printers();
    let picked = app.model.printer().map(|p| p.name.as_str());
    let mut list = Vec::with_capacity(app.model.printers.len() + 1);
    list.push(add_printer(app, form.tight));
    for printer in &app.model.printers {
        let status = PrinterStatus::of(printer);
        let selected = !adding && picked == Some(printer.name.as_str());
        let count = app.model.queued(&printer.name).count();
        let apart = told_apart(&app.model.printers, printer);
        let (state, look) = side_line(app, printer, status);
        let state = match apart {
            Some(apart) => format!("{apart} · {state}"),
            None => state,
        };
        let color: style::TextStyle = if look { style::warning } else { style::muted };
        let names = column::with_capacity(2)
            .push(style::line(style::body(
                printer.title.as_str(),
                if selected {
                    style::accent
                } else {
                    style::plain
                },
            )))
            .push(style::line(style::caption(state, color)))
            .width(Length::Fill);
        let icon = || {
            if look && !matches!(status, PrinterStatus::Trouble(_)) {
                icons::warning()
            } else {
                icons::printer(status, printer.kind)
            }
        };
        // Where the sidebar has names it has room for the picture.
        let shown = (!form.tight)
            .then(|| app.picture_of(printer, PICTURE))
            .flatten()
            .unwrap_or_else(|| {
                let sign = widget::container(style::sign(icon(), look));
                match form.tight {
                    true => sign.into(),
                    false => sign.center_x(Length::Fixed(PICTURE)).into(),
                }
            });
        let content = row::with_capacity(3)
            .spacing(sp.space_xs)
            .align_y(Alignment::Center)
            .push(shown)
            .push(names)
            .push_maybe((count > 0).then(|| style::caption(count.to_string(), style::muted)));
        let pick = Message::Printer(printer.name.clone());
        let title = full_name(&app.model.printers, printer);
        list.push(if form.tight {
            icon_entry(style::sign(icon(), look), selected, title, pick)
        } else {
            style::side_button(content, selected, title, sp.space_xs, pick)
        });
    }
    widget::container(parts::panel(
        list,
        None,
        Length::Fixed(form.sidebar()),
        false,
    ))
    .padding([0, 0, sp.space_xxs, 0])
    .into()
}

/// An entry of the sidebar that is its icon alone, with its words on hover.
fn icon_entry<'a>(
    icon: impl Into<Element<'a, Message>>,
    selected: bool,
    words: String,
    on_press: Message,
) -> Element<'a, Message> {
    let icon = widget::container(icon).center_x(Length::Fill);
    widget::tooltip(
        style::side_button(icon, selected, words.clone(), 0, on_press),
        widget::text::body(words),
        widget::tooltip::Position::Right,
    )
    .into()
}

/// "Add printer", the first line of the list of printers.
fn add_printer<'a>(app: &App, tight: bool) -> Element<'a, Message> {
    let sp = theme::spacing();
    let selected = app.adding_printers();
    let plus = || {
        widget::icon(
            widget::icon::from_name("list-add-symbolic")
                .size(16)
                .handle(),
        )
        .size(16)
    };
    let words = fl!("add-printer-title");
    let press = Message::Setup(SetupMessage::OpenAdd);
    if tight {
        return icon_entry(plus(), selected, words, press);
    }
    let content = row::with_capacity(2)
        .spacing(sp.space_xs)
        .align_y(Alignment::Center)
        .push(plus().class(theme::Svg::custom(|t| widget::svg::Style {
            color: Some(t.cosmic().accent_text_color().into()),
        })))
        .push(style::line(
            widget::text::heading(words.clone()).class(theme::Text::Custom(style::accent)),
        ));
    style::side_button(content, selected, words, sp.space_xs, press)
}

/// The printer's name, with what tells it from another of that name.
pub(super) fn full_name(printers: &[Printer], printer: &Printer) -> String {
    match told_apart(printers, printer) {
        Some(apart) => format!("{} · {apart}", printer.title),
        None => printer.title.clone(),
    }
}

/// The printer's state, and what it says when the state alone tells little. Before them, what
/// tells it from another of its name.
fn under_name<'a>(
    apart: Option<&str>,
    printer: &Printer,
    status: PrinterStatus,
    color: style::TextStyle,
) -> Element<'a, Message> {
    let other = status == PrinterStatus::Trouble(Trouble::Other);
    let state = match apart {
        Some(apart) => format!("{apart} · {}", printer_status(status)),
        None => printer_status(status),
    };
    let Some(words) = printer_says(printer).filter(|_| other) else {
        return style::line(style::caption(state, color)).into();
    };
    let words = format!("{state} · {words}");
    widget::tooltip(
        style::line(style::caption(words.clone(), color)),
        widget::text::body(words),
        widget::tooltip::Position::Bottom,
    )
    .into()
}

fn strip<'a>(app: &'a App, printer: &'a Printer) -> Element<'a, Message> {
    let sp = theme::spacing();
    let compact = app.form().compact;
    let status = PrinterStatus::of(printer);
    let trouble = matches!(status, PrinterStatus::Trouble(_));
    let names = column::with_capacity(2)
        .push(style::line(widget::text::title4(printer.title.as_str())))
        .push(under_name(
            told_apart(&app.model.printers, printer),
            printer,
            status,
            status_style(status),
        ))
        .width(Length::Fill);
    let mut strip = row::with_capacity(5)
        .spacing(sp.space_xs)
        .align_y(Alignment::Center)
        .push(style::circle(icons::printer(status, printer.kind), trouble))
        .push(names);
    let can = printer_controls(printer);
    if can.pause || can.resume {
        let (icon, words, message) = if can.resume {
            (
                "media-playback-start-symbolic",
                fl!("resume"),
                Message::Resume,
            )
        } else {
            (
                "media-playback-pause-symbolic",
                fl!("pause"),
                Message::Pause,
            )
        };
        let content = row::with_capacity(2)
            .spacing(sp.space_xxs)
            .align_y(Alignment::Center)
            .push(widget::icon(widget::icon::from_name(icon).size(16).handle()).size(16))
            .push_maybe((!compact).then(|| widget::text::body(words.clone())));
        let pause = button::custom(
            style::on_button(content, can.resume)
                .center_x(Length::Fill)
                .center_y(Length::Fill),
        )
        .class(if can.resume {
            theme::Button::Suggested
        } else {
            theme::Button::Standard
        })
        .name(words.clone())
        .padding(0)
        .width(Length::Fixed(if compact {
            f32::from(sp.space_l + sp.space_xxs)
        } else {
            PAUSE
        }))
        .height(Length::Fixed(f32::from(sp.space_l)))
        .on_press(message);
        strip = if compact {
            strip.push(widget::tooltip(
                pause,
                widget::text::body(words),
                widget::tooltip::Position::Bottom,
            ))
        } else {
            strip.push(pause)
        };
    }
    strip = strip.push(
        button::icon(widget::icon::from_name("dialog-information-symbolic").size(16))
            .name(fl!("info"))
            .tooltip(fl!("info"))
            .on_press(Message::PrinterInfo),
    );
    widget::container(strip)
        // The printer's sign and two lines.
        .height(Length::Fixed(48.0 + f32::from(sp.space_xxs)))
        .align_y(Alignment::Center)
        .into()
}

/// The entries of a row's menu, with `None` for a line between them.
pub fn menu_entries(app: &App) -> Vec<Option<Command>> {
    use Command::*;
    if app.model.tab() == Tab::Finished {
        return vec![
            Some(Preview),
            Some(Open),
            None,
            Some(PrintAgain),
            None,
            Some(Info),
        ];
    }
    let stopped = app
        .model
        .cursor
        .and_then(|id| app.model.job(id))
        .is_some_and(|job| job.state == JobState::Stopped);
    let mut entries = vec![
        Some(Preview),
        Some(Open),
        None,
        Some(PrintNext),
        Some(MoveUp),
        Some(MoveDown),
        None,
        Some(if stopped { PrintAgain } else { HoldRelease }),
        Some(Delete),
        None,
    ];
    let others = app.model.others();
    if !others.is_empty() {
        entries.extend(others.iter().map(|&(at, _)| Some(MoveTo(at))));
        entries.push(None);
    }
    entries.push(Some(Info));
    entries
}

pub fn row_menu<'a>(app: &'a App, cursor: Option<usize>) -> Element<'a, Message> {
    let sp = theme::spacing();
    let mut list = column::with_capacity(11).padding(sp.space_xxs);
    let mut at = 0;
    let mut headed = false;
    for entry in menu_entries(app) {
        let Some(command) = entry else {
            list = list.push(widget::container(style::divider()).padding([sp.space_xxs, 0]));
            continue;
        };
        if let Command::MoveTo(_) = command
            && !headed
        {
            headed = true;
            let heading = style::caption(fl!("move-to"), style::muted);
            list = list.push(widget::container(heading).padding([sp.space_xxxs, sp.space_xs]));
        }
        let words = if let Command::MoveTo(to) = command {
            let printers = &app.model.printers;
            printers
                .get(to)
                .map_or_else(String::new, |p| full_name(printers, p))
        } else if command == Command::HoldRelease {
            app.hold_words()
        } else if command == Command::PrintAgain && app.model.tab() == Tab::Queue {
            fl!("try-again")
        } else {
            command.words()
        };
        let on = app.enabled(command);
        let key = keys::table()
            .iter()
            .find(|(c, _)| *c == command)
            .map(|(_, bind)| keys::shown(bind))
            .unwrap_or_default();
        let content = row::with_capacity(2)
            .align_y(Alignment::Center)
            .push(
                style::body(words.clone(), if on { style::plain } else { style::faint })
                    .width(Length::Fill),
            )
            .push(style::caption(key, style::muted));
        let entry = button::custom(content)
            .class(theme::Button::MenuItem)
            .name(words)
            .width(Length::Fill)
            .padding([style::line_padding(), f32::from(sp.space_xs)])
            .on_press_maybe(on.then_some(Message::Command(command)));
        // The entry the keyboard is on is tinted like a selected row.
        list = list.push(style::row(entry, cursor == Some(at), false));
        at += 1;
    }
    widget::container(list)
        .width(Length::Fixed(MENU))
        .class(theme::Container::Dropdown)
        .into()
}

fn footer<'a>(app: &'a App) -> Element<'a, Message> {
    let sp = theme::spacing();
    let compact = app.form().compact;
    let several = app.model.selected.len() > 1;
    let mut buttons: Vec<Element<'a, Message>> = Vec::with_capacity(4);
    if several {
        let all = |command| app.enabled(command).then_some(Message::Command(command));
        let trash = widget::icon::from_name("edit-delete-symbolic").size(16);
        buttons.extend([
            button::standard(fl!("print-next"))
                .on_press_maybe(all(Command::PrintNext))
                .into(),
            button::standard(fl!("hold"))
                .on_press_maybe(
                    (!app.selected_that(|c| c.hold).is_empty()).then_some(Message::HoldSelected),
                )
                .into(),
            button::standard(fl!("release"))
                .on_press_maybe(
                    (!app.selected_that(|c| c.release).is_empty())
                        .then_some(Message::ReleaseSelected),
                )
                .into(),
            button::standard(fl!("delete"))
                .leading_icon(trash)
                .on_press_maybe(all(Command::Delete))
                .into(),
        ]);
    }
    // In a compact window the buttons have the whole width, and wrap.
    let line: Element<'a, Message> = if several && compact {
        widget::container(widget::flex_row(buttons).spacing(sp.space_xxs))
            .padding([sp.space_xxs, 0])
            .into()
    } else {
        let summary = style::caption(app.summary(), style::muted).width(Length::Fill);
        let mut line = row::with_capacity(5)
            .spacing(sp.space_xs)
            .align_y(Alignment::Center)
            .push(summary);
        for one in buttons {
            line = line.push(one);
        }
        line.into()
    };
    widget::container(line)
        .height(if several && compact {
            Length::Shrink
        } else {
            Length::Fixed(f32::from(sp.space_l + sp.space_xxs))
        })
        .align_y(Alignment::Center)
        .into()
}

/// The list of printers beside `page`.
fn beside<'a>(app: &'a App, page: Element<'a, Message>) -> Element<'a, Message> {
    let sp = theme::spacing();
    let mut whole = row::with_capacity(2).spacing(sp.space_s);
    if app.printers_listed() {
        whole = whole.push(sidebar(app));
    }
    widget::container(whole.push(page))
        .padding([0, sp.space_s])
        .height(Length::Fill)
        .into()
}

pub fn content(app: &App) -> Element<'_, Message> {
    let sp = theme::spacing();
    if app.adding_printers() {
        return beside(app, setting_view::add_page(app));
    }
    let Some(printer) = app.model.printer() else {
        return match app.model.link {
            Link::Connecting | Link::Up => widget::Space::new()
                .width(Length::Fill)
                .height(Length::Fill)
                .into(),
            Link::Lost => empty::page("dialog-warning-symbolic", fl!("server-lost"))
                .buttons(Some((fl!("try-again"), Message::LookAgain)))
                .view(),
        };
    };
    let switch = || {
        app.form()
            .tight
            .then(|| widget::container(tabs(app)).center_x(Length::Fill))
    };
    if app.model.tab() == Tab::Setup {
        let page = column::with_capacity(2)
            .spacing(sp.space_xxs)
            .push_maybe(switch())
            .push(setting_view::setup_page(app, printer))
            .width(Length::Fill);
        return beside(app, page.into());
    }
    let list = if app.model.rows.is_empty() {
        let words = match app.model.tab() {
            Tab::Queue | Tab::Setup => fl!("no-jobs"),
            Tab::Finished => fl!("no-history"),
        };
        empty::page("printer-symbolic", words).view()
    } else {
        rows::list(app, printer)
    };
    let list = widget::mouse_area(
        style::card(list)
            .padding([sp.space_xxxs, 0])
            .width(Length::Fill)
            .height(Length::Fill),
    )
    .on_enter(Message::OverList(true))
    .on_exit(Message::OverList(false));
    // The switch and the strip are one child, so that the list keeps its place among its
    // siblings, and with it how far it is scrolled, when the switch comes and goes.
    let top = column::with_capacity(2)
        .spacing(sp.space_xxs)
        .push_maybe(switch())
        .push(strip(app, printer));
    let page = column::with_capacity(3)
        .spacing(sp.space_xxs)
        .push(top)
        .push(list)
        .push(footer(app))
        .width(Length::Fill);
    beside(app, page.into())
}

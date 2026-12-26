//! The header, the sidebar, the page around the list, and the drawers.

use cosmic::iced::{Alignment, Length};
use cosmic::widget::menu::{self, Item};
use cosmic::widget::{self, button, column, row};
use cosmic::{Element, theme};
use print_queue_core::words::PrinterStatus;
use print_queue_core::{Printer, printer_controls};

use super::app::{App, MenuAction, Message};
use super::{rows, style};
use crate::keys::{self, Command};
use crate::model::{Link, Tab};
use crate::{fl, icons};

const SIDEBAR: f32 = 230.0;
const SIDEBAR_NARROW: f32 = 200.0;
const SIDEBAR_ICONS: f32 = 48.0;
const FOOTER: f32 = 40.0;
/// Wide enough for "Resume" and "Pause", so that the button stays put.
const PAUSE: f32 = 112.0;
const MENU: f32 = 230.0;
const TABS: f32 = 230.0;

/// The Queue and Finished switch.
fn tabs(app: &App) -> Element<'_, Message> {
    let tabs = widget::segmented_control::horizontal(&app.tabs).on_activate(Message::Tab);
    widget::container(tabs).width(Length::Fixed(TABS)).into()
}

pub fn header_center(app: &App) -> Vec<Element<'_, Message>> {
    if app.model.printer().is_none() || app.tight {
        return Vec::new();
    }
    vec![tabs(app)]
}

/// Whether the list of printers is beside the jobs; one printer needs none.
fn printers_listed(app: &App) -> bool {
    app.model.printers.len() > 1
}

pub fn header_start(app: &App) -> Vec<Element<'_, Message>> {
    let item = |command: Command, enabled: bool| {
        if enabled {
            Item::Button(command.words(), None, MenuAction(command))
        } else {
            Item::ButtonDisabled(command.words(), None, MenuAction(command))
        }
    };
    let mut file = vec![item(Command::Close, true)];
    if app.has_printer_settings {
        let settings = item(Command::PrinterSettings, true);
        file.splice(0..0, [settings, Item::Divider]);
    }
    let act = |command: Command| item(command, app.enabled(command));
    let edit = vec![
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
        Item::Divider,
        act(Command::Preview),
        act(Command::Open),
    ];
    let view = vec![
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
    let icon = widget::container(widget::icon::from_name("printer-symbolic").size(16))
        .padding([0, theme::spacing().space_xxs]);
    vec![icon.into(), bar]
}

fn status_style(status: PrinterStatus) -> style::TextStyle {
    match status {
        PrinterStatus::Trouble(_) => style::warning,
        _ => style::muted,
    }
}

fn sidebar(app: &App) -> Element<'_, Message> {
    let sp = theme::spacing();
    let picked = app.model.printer().map(|p| p.name.as_str());
    let mut list = column::with_capacity(app.model.printers.len()).spacing(sp.space_xxs);
    for printer in &app.model.printers {
        let status = PrinterStatus::of(printer);
        let selected = picked == Some(printer.name.as_str());
        let count = app.model.queued(&printer.name).count();
        let names = column::with_capacity(2)
            .push(style::line(style::body(
                printer.title.as_str(),
                if selected {
                    style::accent
                } else {
                    style::plain
                },
            )))
            .push(style::caption(status.text(), status_style(status)))
            .width(Length::Fill);
        let content = row::with_capacity(3)
            .spacing(sp.space_xs)
            .align_y(Alignment::Center)
            .push(style::sign(
                icons::printer(status, printer.kind),
                matches!(status, PrinterStatus::Trouble(_)),
            ))
            .push(names)
            .push_maybe((count > 0).then(|| style::caption(count.to_string(), style::muted)));
        let pick = Message::Printer(printer.name.clone());
        let title = printer.title.clone();
        list = list.push(if app.tight {
            let sign = style::sign(
                icons::printer(status, printer.kind),
                matches!(status, PrinterStatus::Trouble(_)),
            );
            icon_entry(sign, selected, title, pick)
        } else {
            style::side_button(content, selected, title, pick)
        });
    }
    let mut side = column::with_capacity(2)
        .push(widget::scrollable(list).height(Length::Fill))
        .width(Length::Fixed(if app.tight {
            SIDEBAR_ICONS
        } else if app.narrow {
            SIDEBAR_NARROW
        } else {
            SIDEBAR
        }));
    if app.has_printer_settings {
        side = side.push(add_printers(app.tight));
    }
    side.into()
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
        style::side_button(icon, selected, words.clone(), on_press),
        widget::text::body(words),
        widget::tooltip::Position::Right,
    )
    .into()
}

/// The way to the program that adds and removes printers, under the list of them.
fn add_printers<'a>(tight: bool) -> Element<'a, Message> {
    let sp = theme::spacing();
    let content = row::with_capacity(2)
        .spacing(sp.space_xs)
        .align_y(Alignment::Center)
        .push(
            widget::icon(
                widget::icon::from_name("list-add-symbolic")
                    .size(16)
                    .handle(),
            )
            .size(16),
        )
        .push(style::line(style::body(
            fl!("add-remove-printers"),
            style::muted,
        )));
    let words = fl!("add-remove-printers");
    let entry = if tight {
        let plus = widget::icon::from_name("list-add-symbolic")
            .size(16)
            .handle();
        icon_entry(
            widget::icon(plus).size(16),
            false,
            words,
            Message::PrinterSettings,
        )
    } else {
        style::side_button(content, false, words, Message::PrinterSettings)
    };
    widget::container(entry)
        .height(Length::Fixed(FOOTER))
        .align_y(Alignment::Center)
        .into()
}

fn strip<'a>(app: &'a App, printer: &'a Printer) -> Element<'a, Message> {
    let sp = theme::spacing();
    let status = PrinterStatus::of(printer);
    let trouble = matches!(status, PrinterStatus::Trouble(_));
    let names = column::with_capacity(2)
        .push(style::line(widget::text::title4(printer.title.as_str())))
        .push(style::caption(status.text(), status_style(status)))
        .width(Length::Fill);
    let mut strip = row::with_capacity(5)
        .spacing(sp.space_xs)
        .align_y(Alignment::Center)
        .push(style::circle(icons::printer(status, printer.kind), trouble))
        .push(names);
    let filter = status == PrinterStatus::Trouble(print_queue_core::words::Trouble::FilterMissing);
    if filter && app.has_printer_settings {
        strip = strip
            .push(button::standard(fl!("printer-settings")).on_press(Message::PrinterSettings));
    }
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
            .push(widget::text::body(words.clone()));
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
        .name(words)
        .width(Length::Fixed(PAUSE))
        .height(Length::Fixed(32.0))
        .on_press(message);
        strip = strip.push(pause);
    }
    // With no list of printers there is no entry under it.
    if !filter && !printers_listed(app) && app.has_printer_settings {
        strip = strip.push(
            button::icon(widget::icon::from_name("emblem-system-symbolic").size(16))
                .name(fl!("printer-settings"))
                .tooltip(fl!("printer-settings"))
                .on_press(Message::PrinterSettings),
        );
    }
    strip = strip.push(
        button::icon(widget::icon::from_name("dialog-information-symbolic").size(16))
            .name(fl!("info"))
            .tooltip(fl!("info"))
            .on_press(Message::PrinterInfo),
    );
    widget::container(strip)
        .height(Length::Fixed(56.0))
        .align_y(Alignment::Center)
        .into()
}

/// An icon and a line in the middle of the window.
fn empty<'a>(
    words: String,
    action: Option<Element<'a, Message>>,
    icon: &'a str,
) -> Element<'a, Message> {
    let sp = theme::spacing();
    let block = column::with_capacity(3)
        .spacing(sp.space_s)
        .align_x(Alignment::Center)
        .push(style::big_circle(icon))
        .push(widget::text::title4(words))
        .push_maybe(action);
    widget::container(block).center(Length::Fill).into()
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
    vec![
        Some(Preview),
        Some(Open),
        None,
        Some(PrintNext),
        Some(MoveUp),
        Some(MoveDown),
        None,
        Some(HoldRelease),
        Some(Delete),
        None,
        Some(Info),
    ]
}

pub fn row_menu<'a>(app: &'a App, cursor: Option<usize>) -> Element<'a, Message> {
    let sp = theme::spacing();
    let mut list = column::with_capacity(11).padding(sp.space_xxs);
    let mut at = 0;
    for entry in menu_entries(app) {
        let Some(command) = entry else {
            list = list.push(widget::container(style::divider()).padding([sp.space_xxs, 0]));
            continue;
        };
        let words = if command == Command::HoldRelease {
            app.hold_words()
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
            .padding([sp.space_xxs, sp.space_xs])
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
    let mut line = row::with_capacity(6)
        .spacing(sp.space_xs)
        .align_y(Alignment::Center)
        .push(style::caption(app.summary(), style::muted).width(Length::Fill));
    if app.model.selected.len() > 1 {
        let all = |command| app.enabled(command).then_some(Message::Command(command));
        line = line
            .push(button::standard(fl!("print-next")).on_press_maybe(all(Command::PrintNext)))
            .push(button::standard(fl!("hold")).on_press_maybe(
                (!app.selected_that(|c| c.hold).is_empty()).then_some(Message::HoldSelected),
            ))
            .push(button::standard(fl!("release")).on_press_maybe(
                (!app.selected_that(|c| c.release).is_empty()).then_some(Message::ReleaseSelected),
            ))
            .push(button::standard(fl!("delete")).on_press_maybe(all(Command::Delete)));
    }
    widget::container(line)
        .height(Length::Fixed(FOOTER))
        .align_y(Alignment::Center)
        .into()
}

pub fn content(app: &App) -> Element<'_, Message> {
    let sp = theme::spacing();
    let Some(printer) = app.model.printer() else {
        return match app.model.link {
            Link::Connecting => widget::Space::new()
                .width(Length::Fill)
                .height(Length::Fill)
                .into(),
            Link::Lost => empty(fl!("server-lost"), None, "dialog-warning-symbolic"),
            Link::Up => empty(
                fl!("no-printers"),
                app.has_printer_settings.then(|| {
                    button::suggested(fl!("printer-settings"))
                        .on_press(Message::PrinterSettings)
                        .into()
                }),
                "printer-symbolic",
            ),
        };
    };
    let list = if app.model.rows.is_empty() {
        let words = match app.model.tab() {
            Tab::Queue => fl!("no-jobs"),
            Tab::Finished => fl!("no-finished"),
        };
        empty(words, None, "printer-symbolic")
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
    let page = column::with_capacity(4)
        .spacing(sp.space_xxs)
        .push_maybe(
            app.tight
                .then(|| widget::container(tabs(app)).center_x(Length::Fill)),
        )
        .push(strip(app, printer))
        .push(list)
        .push(footer(app))
        .width(Length::Fill);
    let mut whole = row::with_capacity(2).spacing(sp.space_s);
    if printers_listed(app) {
        whole = whole.push(sidebar(app));
    }
    widget::container(whole.push(page))
        .padding([0, sp.space_s])
        .height(Length::Fill)
        .into()
}

//! What the drawers hold: a job, a printer, the settings and the keys.

use chrono::{Local, TimeZone};
use cosmic::iced::{Alignment, Color, Length};
use cosmic::widget::{self, column, row};
use cosmic::{Element, theme};
use pressman_core::words::{JobStatus, PrinterStatus, printer_says};
use pressman_core::{Job, JobState, Printer, Supply};

use crate::words::{job_status, printer_status};

use super::app::{App, Message};
use super::style;
use crate::keys::{self, Command};
use crate::settings::Icon;
use crate::{fl, format};

fn field<'a>(name: String, value: String) -> Element<'a, Message> {
    widget::settings::item::builder(name)
        .control(style::body(value, style::muted))
        .into()
}

/// The server's own words about a printer's trouble, on as many lines as they need.
fn said<'a>(message: &str) -> Element<'a, Message> {
    widget::settings::item_row(vec![
        style::body(message.to_owned(), style::muted)
            .width(Length::Fill)
            .into(),
    ])
    .into()
}

/// A line of the shortcuts: the label wraps and the keys keep their width.
fn key_line<'a>(words: String, keys: String) -> Element<'a, Message> {
    widget::settings::item_row(vec![
        widget::text::body(words).width(Length::Fill).into(),
        style::body(keys, style::muted).into(),
    ])
    .into()
}

pub fn job<'a>(app: &'a App, job: &'a Job) -> Element<'a, Message> {
    let sp = theme::spacing();
    let printer = app.model.printer();
    let pages = app.pages(job);
    let picture = widget::container(app.picture(job, 140.0, false)).center_x(Length::Fill);
    let mut list = widget::settings::section().add(field(
        fl!("field-status"),
        job_status(JobStatus::of(job, printer), pages),
    ));
    // Why a job stopped or was given up.
    if let Some(message) = job
        .message
        .as_deref()
        .filter(|_| matches!(job.state, JobState::Stopped | JobState::Aborted))
    {
        list = list.add(said(message));
    }
    if let Some(words) = printer
        .filter(|_| job.state == JobState::Processing)
        .and_then(printer_says)
    {
        list = list.add(said(&words));
    }
    if let Some(pages) = pages {
        list = list.add(field(fl!("field-pages"), pages.to_string()));
    }
    list = list.add(field(fl!("field-copies"), job.copies.to_string()));
    if let Some(bytes) = job.size_bytes {
        list = list.add(field(fl!("field-size"), format::size(bytes)));
    }
    if let Some(sent) = job.created.and_then(|t| Local.timestamp_opt(t, 0).single()) {
        list = list.add(field(fl!("field-sent"), format::when(&sent, &Local::now())));
    }
    list = list.add(field(fl!("field-number"), job.id.to_string()));
    column::with_capacity(2)
        .spacing(sp.space_s)
        .push(picture)
        .push(list)
        .into()
}

/// The color for a supply, from the printer's own. The pure colors most printers report glare or
/// vanish on some backgrounds, so inks stand in for them. Black and white would not show on
/// every background, and are drawn in gray.
fn tint(color: Option<&str>) -> Option<Color> {
    let hex = color?.strip_prefix('#')?;
    let part = |at: usize| u8::from_str_radix(hex.get(at..at + 2)?, 16).ok();
    let (r, g, b) = match (part(0)?, part(2)?, part(4)?) {
        (0, 255, 255) => (0x00, 0xa5, 0xc8),
        (255, 0, 255) => (0xd0, 0x38, 0x8f),
        (255, 255, 0) => (0xe8, 0xc2, 0x1a),
        other => other,
    };
    let light = (u32::from(r) * 3 + u32::from(g) * 6 + u32::from(b)) / 10;
    (30..=225)
        .contains(&light)
        .then(|| Color::from_rgb8(r, g, b))
}

pub fn supply<'a>(supply: &'a Supply) -> Element<'a, Message> {
    let sp = theme::spacing();
    let level = match supply.level {
        Some(level) if supply.low => style::body(fl!("supply-low", level = level), style::warning),
        Some(level) => style::body(format!("{level}%"), style::plain),
        None => style::body("?", style::muted),
    };
    let head = row::with_capacity(2)
        .align_y(Alignment::Center)
        .push(style::body(supply.name.as_str(), style::plain).width(Length::Fill))
        .push(level);
    let mut block = column::with_capacity(2).spacing(sp.space_xxs).push(head);
    if let Some(level) = supply.level {
        block = block.push(style::level(
            f32::from(level) / 100.0,
            tint(supply.color.as_deref()),
        ));
    }
    block.into()
}

pub fn printer<'a>(printer: &'a Printer) -> Element<'a, Message> {
    let status = PrinterStatus::of(printer);
    let mut facts =
        widget::settings::section().add(field(fl!("field-status"), printer_status(status)));
    if let Some(words) = printer_says(printer) {
        facts = facts.add(said(&words));
    }
    if let Some(location) = &printer.location {
        facts = facts.add(field(fl!("field-location"), location.clone()));
    }
    if let Some(address) = &printer.address {
        facts = facts.add(field(fl!("field-address"), address.clone()));
    }
    facts.into()
}

pub fn settings(app: &App) -> Element<'_, Message> {
    let here = !app.not_in_panel;
    // With no applet the choice has no effect, and is shown in gray.
    let icon: Element<'_, Message> = if here {
        widget::segmented_control::horizontal(&app.icon_choice)
            .on_activate(Message::IconChoice)
            .width(Length::Shrink)
            .into()
    } else {
        style::body(icon_words(app.settings.icon), style::faint).into()
    };
    let notify = widget::toggler(app.settings.notify_finished)
        .on_toggle_maybe(here.then_some(Message::Notify));
    let small = widget::toggler(app.settings.small_window)
        .on_toggle_maybe(here.then_some(Message::SmallWindow));
    let mut section = widget::settings::section().title(fl!("settings-panel"));
    if !here {
        let add = widget::button::standard(fl!("add-to-panel")).on_press(Message::AddToPanel);
        section = section.add(widget::settings::item::builder(fl!("not-in-panel")).control(add));
    }
    section
        .add(widget::settings::item::builder(fl!("settings-show")).control(icon))
        .add(widget::settings::item::builder(fl!("settings-notify")).control(notify))
        .add(widget::settings::item::builder(fl!("settings-small-window")).control(small))
        .into()
}

/// The words of the two choices for the icon.
pub fn icon_words(icon: Icon) -> String {
    match icon {
        Icon::WhilePrinting => fl!("icon-printing"),
        Icon::Always => fl!("icon-always"),
    }
}

/// A line of the shortcuts: its words and the commands whose keys it shows.
pub type Line = (String, Vec<Command>);

/// The keys, from the table the window handles, grouped in the order of the menus and then
/// those of the lists. Pairs that belong together share a line.
pub fn shortcut_groups() -> Vec<(String, Vec<Line>)> {
    use Command::*;
    let one = |c: Command| (c.words(), vec![c]);
    vec![
        (
            fl!("menu-file"),
            vec![one(AddPrinter), one(PauseResume), one(Quit)],
        ),
        (
            fl!("menu-edit"),
            vec![
                one(Undo),
                one(SelectAll),
                one(PrintNext),
                (fl!("shortcut-move"), vec![MoveUp, MoveDown]),
                one(HoldRelease),
                one(Delete),
                one(Preview),
                one(Open),
            ],
        ),
        (
            fl!("menu-view"),
            vec![
                one(ShowQueue),
                one(ShowFinished),
                one(ShowSetup),
                one(NextPrinter),
                one(Info),
                one(Settings),
                one(Shortcuts),
            ],
        ),
        (
            fl!("shortcuts-lists"),
            vec![
                (fl!("shortcut-row"), vec![Up, Down]),
                (fl!("shortcut-extend"), vec![ExtendUp, ExtendDown]),
                (fl!("shortcut-ends"), vec![First, Last]),
                (fl!("shortcut-page"), vec![PageUp, PageDown]),
                one(Menu),
            ],
        ),
    ]
}

pub fn shortcuts<'a>() -> Element<'a, Message> {
    let table = keys::table();
    let groups = shortcut_groups().into_iter().map(|(title, lines)| {
        let section = widget::settings::section().title(title);
        lines
            .into_iter()
            .fold(section, |section, (words, commands)| {
                let chords: Vec<String> = table
                    .iter()
                    .filter(|(c, _)| commands.contains(c))
                    .map(|(_, bind)| keys::shown(bind))
                    .collect();
                section.add(key_line(words, chords.join(", ")))
            })
            .into()
    });
    widget::settings::view_column(groups.collect()).into()
}

//! What the drawers hold: a job, a printer, the settings and the keys.

use chrono::{Local, TimeZone};
use cosmic::iced::{Alignment, Color, Length};
use cosmic::widget::{self, column, row};
use cosmic::{Element, theme};
use print_queue_core::words::{JobStatus, PrinterStatus};
use print_queue_core::{Job, Printer, Supply};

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

pub fn job<'a>(app: &'a App, job: &'a Job) -> Element<'a, Message> {
    let sp = theme::spacing();
    let printer = app.model.printer();
    let pages = app.pages(job);
    let picture = widget::container(app.picture(job, 140.0, false)).center_x(Length::Fill);
    let mut list = widget::settings::section().add(field(
        fl!("field-status"),
        JobStatus::of(job, printer).text(pages),
    ));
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

/// The printer's own color for a supply. Black and white would not show on every background,
/// so they are drawn in gray.
fn tint(color: Option<&str>) -> Option<Color> {
    let hex = color?.strip_prefix('#')?;
    let part = |at: usize| u8::from_str_radix(hex.get(at..at + 2)?, 16).ok();
    let (r, g, b) = (part(0)?, part(2)?, part(4)?);
    let light = (u32::from(r) * 3 + u32::from(g) * 6 + u32::from(b)) / 10;
    (30..=225)
        .contains(&light)
        .then(|| Color::from_rgb8(r, g, b))
}

fn supply<'a>(supply: &'a Supply) -> Element<'a, Message> {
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

pub fn printer<'a>(app: &'a App, printer: &'a Printer) -> Element<'a, Message> {
    let sp = theme::spacing();
    let mut all = column::with_capacity(3).spacing(sp.space_s);
    if !printer.supplies.is_empty() {
        let mut list = widget::settings::section().title(fl!("supplies"));
        for one in &printer.supplies {
            list = list.add(supply(one));
        }
        all = all.push(list);
    }
    let mut facts = widget::settings::section().add(field(
        fl!("field-status"),
        PrinterStatus::of(printer).text().into(),
    ));
    if let Some(paper) = &printer.paper {
        facts = facts.add(field(fl!("field-paper"), format::paper(paper)));
    }
    all = all.push(facts);
    if app.has_test_page {
        all = all.push(
            widget::button::standard(fl!("print-test-page")).on_press(Message::PrintTestPage),
        );
    }
    if app.has_printer_settings {
        all = all.push(
            widget::button::standard(fl!("printer-settings")).on_press(Message::PrinterSettings),
        );
    }
    all.into()
}

pub fn settings(app: &App) -> Element<'_, Message> {
    let icon = widget::segmented_control::horizontal(&app.icon_choice)
        .on_activate(Message::IconChoice)
        .width(Length::Shrink);
    widget::settings::section()
        .add(widget::settings::item::builder(fl!("settings-icon")).control(icon))
        .add(
            widget::settings::item::builder(fl!("settings-notify"))
                .control(widget::toggler(app.settings.notify_finished).on_toggle(Message::Notify)),
        )
        .into()
}

/// The words of the two choices for the icon.
pub fn icon_words(icon: Icon) -> String {
    match icon {
        Icon::WhilePrinting => fl!("icon-printing"),
        Icon::Always => fl!("icon-always"),
    }
}

/// The keys, from the table the window handles. Pairs that belong together share a line.
pub fn shortcut_lines() -> Vec<(String, Vec<Command>)> {
    use Command::*;
    let one = |c: Command| (c.words(), vec![c]);
    vec![
        one(PrintNext),
        (fl!("shortcut-move"), vec![MoveUp, MoveDown]),
        one(HoldRelease),
        one(Delete),
        one(Undo),
        one(SelectAll),
        (fl!("shortcut-row"), vec![Up, Down]),
        (fl!("shortcut-extend"), vec![ExtendUp, ExtendDown]),
        one(Menu),
        one(Preview),
        one(Open),
        one(Info),
        one(PauseResume),
        one(NextPrinter),
        one(Settings),
        one(Shortcuts),
        one(Close),
    ]
}

pub fn shortcuts<'a>() -> Element<'a, Message> {
    let table = keys::table();
    let mut list = widget::settings::section();
    for (words, commands) in shortcut_lines() {
        let chords: Vec<String> = table
            .iter()
            .filter(|(c, _)| commands.contains(c))
            .map(|(_, bind)| keys::shown(bind))
            .collect();
        list = list.add(field(words, chords.join(", ")));
    }
    list.into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_key_is_listed() {
        let listed: Vec<Command> = shortcut_lines().into_iter().flat_map(|l| l.1).collect();
        for (command, _) in keys::table() {
            assert!(listed.contains(&command), "{command:?}");
        }
    }

    #[test]
    fn black_and_white_supplies_are_gray() {
        assert_eq!(tint(Some("#000000")), None);
        assert_eq!(tint(Some("#FFFFFF")), None);
        assert_eq!(tint(Some("#00FFFF")), Some(Color::from_rgb8(0, 255, 255)));
        assert_eq!(tint(Some("red")), None);
        assert_eq!(tint(None), None);
    }
}

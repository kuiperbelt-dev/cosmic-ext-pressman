//! The icon on the panel and the popup.

use cosmic::app::Task;
use cosmic::iced::core::window;
use cosmic::iced::{Alignment, Color, Length, Rectangle};
use cosmic::surface::action::app_popup;
use cosmic::widget::{self, button, column, container, mouse_area, row};
use cosmic::{Element, Theme, theme};
use print_queue_core::words::{
    JobStatus, PrinterStatus, Trouble, job_title, printer_says, told_apart,
};
use print_queue_core::{JobState, Printer, job_controls, printer_controls};

use super::{Applet, Message};
use crate::model::{Link, Row, how_far, progress};
use crate::popup::{Badge, Face, Section};
use crate::ui::style;
use crate::{fl, icons};

const ROW: f32 = 56.0;
const THUMB: f32 = 34.0;
/// Two buttons, or "Undo" or "Start over" in their place.
const END: f32 = 96.0;
const BUTTON: f32 = 32.0;
/// Wide enough for "Resume" and "Pause".
const PAUSE: f32 = 96.0;
const MORE: f32 = 20.0;
/// The printers scroll above this height, or above less on a low screen.
const TALL: f32 = 640.0;
/// What of a screen's height is not for the printers: the panel, the two entries under them and
/// margins.
const AROUND: f32 = 176.0;
/// The printers get this much however low the screen is.
const LOWEST: f32 = 200.0;

/// How high the printers may be, given the heights of the screens. The popup does not know
/// which screen it opens on, so the lowest one counts.
pub fn tall(screens: impl Iterator<Item = i32>) -> f32 {
    screens
        .filter(|&h| h > 0)
        .min()
        .map_or(TALL, |h| (h as f32 - AROUND).clamp(LOWEST, TALL))
}

const NOTHING: f32 = 2.0;
const BADGE: f32 = 15.0;
const BAR: f32 = 3.0;

fn badge<'a>(badge: Badge) -> Element<'a, Message> {
    let content: Element<'a, Message> = match badge {
        Badge::Count(n) => widget::text(n.to_string())
            .size(11)
            .font(cosmic::font::bold())
            .into(),
        Badge::Trouble => widget::text("!").size(11).font(cosmic::font::bold()).into(),
        Badge::Paused => widget::icon(
            widget::icon::from_name("media-playback-pause-symbolic")
                .size(16)
                .handle(),
        )
        .size(9)
        .into(),
    };
    container(content)
        .center_y(Length::Fixed(BADGE))
        .align_x(Alignment::Center)
        .padding([0, 4])
        .style(move |t: &Theme| {
            let cosmic = t.cosmic();
            let (back, text): (Color, Color) = match badge {
                Badge::Count(_) => (
                    cosmic.accent_color().into(),
                    cosmic.on_accent_color().into(),
                ),
                Badge::Trouble => (
                    cosmic.warning_color().into(),
                    cosmic.on_warning_color().into(),
                ),
                Badge::Paused => (
                    faded(cosmic.on_bg_color().into(), 0.6),
                    cosmic.bg_color().into(),
                ),
            };
            container::Style {
                background: Some(back.into()),
                text_color: Some(text),
                icon_color: Some(text),
                border: cosmic::iced::Border {
                    radius: (BADGE / 2.0).into(),
                    ..Default::default()
                },
                ..Default::default()
            }
        })
        .into()
}

fn faded(mut color: Color, alpha: f32) -> Color {
    color.a = alpha;
    color
}

/// The track under the icon and its badge, filled as far as the job on the printer is.
fn track<'a>(face: Face, width: f32) -> Element<'a, Message> {
    let part = face.bar.unwrap_or(0.0).clamp(0.0, 1.0);
    let trouble = face.badge == Some(Badge::Trouble);
    let piece = move |wide: f32, filled: bool| {
        container(widget::Space::new().height(Length::Fixed(BAR)))
            .width(Length::Fixed(wide))
            .style(move |t: &Theme| {
                let cosmic = t.cosmic();
                let color: Color = match (filled, trouble) {
                    (true, false) => cosmic.accent_color().into(),
                    (true, true) => cosmic.warning_color().into(),
                    (false, _) => faded(cosmic.on_bg_color().into(), 0.2),
                };
                container::Style {
                    background: Some(color.into()),
                    border: cosmic::iced::Border {
                        radius: cosmic.corner_radii.radius_xs.into(),
                        ..Default::default()
                    },
                    ..Default::default()
                }
            })
    };
    let filled = (width * part).round();
    let mut bar = widget::row::with_capacity(2);
    if filled > 0.0 {
        bar = bar.push(piece(filled, true));
    }
    if filled < width {
        bar = bar.push(piece(width - filled, false));
    }
    bar.into()
}

/// The icon on the panel, or nothing at all. It stays while its popup is open.
pub fn panel(app: &Applet) -> Element<'_, Message> {
    let applet = &app.core_ref().applet;
    let face = match app.face() {
        Some(face) => face,
        None if app.popup_id().is_some() => Face {
            badge: None,
            bar: None,
        },
        None => {
            // As small as a surface may be: winit keeps the minimum width at 2 or more.
            let nothing = widget::Space::new()
                .width(Length::Fixed(NOTHING))
                .height(Length::Fixed(NOTHING));
            return applet.autosize_window(nothing).into();
        }
    };
    let (size, _) = applet.suggested_size(true);
    let (major, minor) = applet.suggested_padding(true);
    let (size, major, minor) = (f32::from(size), f32::from(major), f32::from(minor));
    let trouble = face.badge == Some(Badge::Trouble);
    let icon = widget::icon(
        widget::icon::from_name("printer-symbolic")
            .size(size as u16)
            .handle(),
    )
    .size(size as u16);
    let icon = container(icon).style(move |t: &Theme| container::Style {
        icon_color: trouble.then(|| t.cosmic().warning_color().into()),
        ..Default::default()
    });
    let horizontal = applet.is_horizontal();
    let mut content = column::with_capacity(2)
        .spacing(2)
        .align_x(Alignment::Center);
    match face.badge {
        None => content = content.push(icon),
        Some(shown) if horizontal => {
            let top = row::with_capacity(2)
                .spacing(4)
                .align_y(Alignment::Center)
                .push(icon)
                .push(badge(shown));
            // As wide as the icon, the space and a one-figure badge; two figures are wider.
            let wide = match shown {
                Badge::Count(n) if n > 9 => size + 4.0 + 22.0,
                _ => size + 4.0 + BADGE,
            };
            content = content.push(top).push(track(face, wide));
        }
        Some(shown) => {
            content = content
                .push(icon)
                .push(badge(shown))
                .push(track(face, size))
        }
    }
    let (width, height, padding) = if horizontal {
        (
            Length::Shrink,
            Length::Fixed(size + 2.0 * minor),
            [0.0, major],
        )
    } else {
        (
            Length::Fixed(size + 2.0 * minor),
            Length::Shrink,
            [major, 0.0],
        )
    };
    let content = if horizontal {
        container(content).center_y(Length::Fill)
    } else {
        container(content).center_x(Length::Fill)
    };
    let have = app.popup_id().is_some();
    let pressable = button::custom(content)
        .class(theme::Button::AppletIcon)
        .width(width)
        .height(height)
        .padding(padding)
        .name(crate::APP_NAME)
        .selected(have)
        .on_press_with_rectangle(|offset, bounds| {
            Message::Open(Rectangle {
                x: bounds.x - offset.x,
                y: bounds.y - offset.y,
                ..bounds
            })
        });
    applet.autosize_window(pressable).into()
}

/// Opens the popup under the icon at `at`.
pub fn open_popup(id: window::Id, at: Rectangle) -> Task<Message> {
    let popup = app_popup::<Applet>(
        |_| Default::default(),
        move |app: &mut Applet| {
            let applet = &app.core_ref().applet;
            let main = app.core_ref().main_window_id();
            let mut settings = applet.get_popup_settings(
                main.unwrap_or(window::Id::RESERVED),
                id,
                None,
                None,
                None,
            );
            settings.positioner.anchor_rect = Rectangle {
                x: at.x as i32,
                y: at.y as i32,
                width: at.width as i32,
                height: at.height as i32,
            };
            settings
        },
        Some(Box::new(|app: &Applet| {
            Element::from(app.core_ref().applet.popup_container(popup(app)))
                .map(cosmic::Action::App)
        })),
    );
    cosmic::task::message(cosmic::Action::Surface(popup))
}

fn divider<'a>() -> Element<'a, Message> {
    let sp = theme::spacing();
    container(style::divider())
        .padding([sp.space_xxs, sp.space_m])
        .into()
}

fn header<'a>(printers: &[Printer], printer: &'a Printer) -> Element<'a, Message> {
    let sp = theme::spacing();
    let status = PrinterStatus::of(printer);
    let trouble = matches!(status, PrinterStatus::Trouble(_));
    let state = match told_apart(printers, printer) {
        Some(apart) => format!("{apart} · {}", status.text()),
        None => status.text().to_owned(),
    };
    let names = column::with_capacity(2)
        .push(style::line(widget::text::heading(printer.title.as_str())))
        .push(style::line(style::caption(
            printer_says(printer)
                .filter(|_| status == PrinterStatus::Trouble(Trouble::Other))
                .map_or_else(|| state.clone(), |words| format!("{state} · {words}")),
            if trouble {
                style::warning
            } else {
                style::muted
            },
        )))
        .width(Length::Fill);
    let can = printer_controls(printer);
    let end: Element<'a, Message> = if can.pause || can.resume {
        let (words, message) = if can.resume {
            (fl!("resume"), Message::Resume(printer.name.clone()))
        } else {
            (fl!("pause"), Message::Pause(printer.name.clone()))
        };
        button::custom(
            style::on_button(widget::text::body(words.clone()), can.resume)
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
        .height(Length::Fixed(BUTTON))
        .on_press(message)
        .into()
    } else {
        widget::Space::new().width(Length::Fixed(PAUSE)).into()
    };
    // As wide as a job's picture, so that the names line up with the titles.
    let sign = container(style::sign(icons::printer(status, printer.kind), trouble))
        .center_x(Length::Fixed((THUMB * 0.76).round()));
    row::with_capacity(3)
        .spacing(sp.space_xs)
        .align_y(Alignment::Center)
        .padding([0, sp.space_m])
        .height(Length::Fixed(44.0))
        .push(sign)
        .push(names)
        .push(end)
        .into()
}

fn icon_button<'a>(name: &'static str, words: String, on_press: Message) -> Element<'a, Message> {
    button::icon(widget::icon::from_name(name).size(16))
        .name(words.clone())
        .tooltip(words)
        .on_press(on_press)
        .into()
}

fn space<'a>() -> Element<'a, Message> {
    widget::Space::new().width(Length::Fixed(BUTTON)).into()
}

/// The buttons of a row, or the way back from its deletion.
fn end<'a>(app: &Applet, entry: &Row, printer: &Printer) -> Element<'a, Message> {
    let id = entry.job.id;
    if let Some(printing) = app.model.pending(id) {
        let words = if printing {
            fl!("start-over")
        } else {
            fl!("undo")
        };
        return button::custom(
            container(widget::text::body(words.clone()))
                .center_x(Length::Fill)
                .center_y(Length::Fill),
        )
        .class(theme::Button::Standard)
        .name(words)
        .width(Length::Fill)
        .height(Length::Fixed(BUTTON))
        .on_press(Message::Undo(id))
        .into();
    }
    let can = if entry.gone {
        Default::default()
    } else {
        job_controls(&entry.job, printer)
    };
    let stopped = !entry.gone && entry.job.state == JobState::Stopped;
    let first = if stopped && can.print_again {
        icon_button(
            "view-refresh-symbolic",
            fl!("try-again"),
            Message::PrintAgain(id),
        )
    } else if can.release {
        icon_button(
            "media-playback-start-symbolic",
            fl!("release"),
            Message::Release(id),
        )
    } else if can.hold {
        icon_button(
            "media-playback-pause-symbolic",
            fl!("hold"),
            Message::Hold(id),
        )
    } else {
        space()
    };
    let second = if can.delete {
        icon_button("edit-delete-symbolic", fl!("delete"), Message::Delete(id))
    } else {
        space()
    };
    row::with_capacity(2)
        .align_y(Alignment::Center)
        .push(first)
        .push(second)
        .into()
}

/// The lines under a job's title.
fn state<'a>(app: &Applet, entry: &Row, printer: &Printer) -> Element<'a, Message> {
    let job = &entry.job;
    if let Some(words) = app.note(job.id) {
        return style::caption(words.to_owned(), style::muted).into();
    }
    let pages = app.pictures.pages(job);
    let count = pages.map(|n| fl!("pages", count = n));
    if let Some(printing) = app.model.pending(job.id) {
        let status = if printing {
            JobStatus::Interrupted
        } else {
            JobStatus::Deleted
        };
        return style::caption(status.text(None), style::muted).into();
    }
    if entry.gone {
        return style::caption(app.model.ending(job.id).text(None), style::muted).into();
    }
    let (status, done, total) = how_far(job, Some(printer), pages);
    let trouble = status.is_trouble();
    let words_style = if trouble {
        style::warning
    } else {
        style::muted
    };
    if let Some(part) = progress(status, done, total)
        && status != JobStatus::StartsOver
    {
        // The same words as the window's row; the bar says how far the job got.
        let words = status.text(total);
        return column::with_capacity(2)
            .spacing(2)
            // Room for the letters that reach below the line in the title above.
            .padding([4, 0, 0, 0])
            .push(style::progress(part, trouble))
            .push(style::caption(words, words_style))
            .into();
    }
    let words = match status {
        JobStatus::Waiting => count,
        JobStatus::Printing { .. } => Some(status.text(total)),
        other => {
            let parts = [Some(other.text(total)), count];
            Some(parts.into_iter().flatten().collect::<Vec<_>>().join(" · "))
        }
    };
    style::caption(words.unwrap_or_else(|| status.text(total)), words_style).into()
}

fn line<'a>(app: &'a Applet, entry: &'a Row, printer: &'a Printer) -> Element<'a, Message> {
    let sp = theme::spacing();
    let job = &entry.job;
    let faint = entry.gone || app.model.pending(job.id).is_some();
    let title = style::body(
        job_title(job),
        if faint { style::faint } else { style::plain },
    );
    let names = column::with_capacity(2)
        .push(style::line(title))
        .push(state(app, entry, printer))
        .width(Length::Fill);
    let mut picture = app.pictures.picture(job, THUMB, faint);
    if !faint && app.can_preview(job) {
        picture = mouse_area(picture)
            .on_press(Message::Peek(job.id))
            .interaction(cosmic::iced::mouse::Interaction::Pointer)
            .into();
    }
    row::with_capacity(3)
        .spacing(sp.space_xs)
        .align_y(Alignment::Center)
        .padding([0, sp.space_xs, 0, sp.space_m])
        .height(Length::Fixed(ROW))
        .push(picture)
        .push(names)
        .push(
            container(end(app, entry, printer))
                .width(Length::Fixed(END))
                .align_x(Alignment::End),
        )
        .into()
}

fn section<'a>(app: &'a Applet, section: &'a Section) -> Option<Element<'a, Message>> {
    let sp = theme::spacing();
    let printer = app
        .model
        .printers
        .iter()
        .find(|p| p.name == section.printer)?;
    let mut col =
        column::with_capacity(section.rows.len() + 2).push(header(&app.model.printers, printer));
    for entry in &section.rows {
        col = col.push(line(app, entry, printer));
    }
    if let Some(more) = section.more {
        // Empty rather than "0 more" when the rest have left while the line has to stay.
        let words = if more > 0 {
            fl!("more", count = more)
        } else {
            String::new()
        };
        col = col.push(
            container(style::caption(words, style::muted))
                .height(Length::Fixed(MORE))
                .padding([0, 0, 0, sp.space_m + 26 + sp.space_xs]),
        );
    }
    Some(col.into())
}

/// A line under the printers that starts a program.
fn entry<'a>(words: String, on_press: Message) -> Element<'a, Message> {
    cosmic::applet::menu_button(widget::text::body(words.clone()))
        .name(words)
        .on_press(on_press)
        .into()
}

fn popup(app: &Applet) -> Element<'_, Message> {
    let sp = theme::spacing();
    let mut list = column::with_capacity(app.popup.sections.len() * 2);
    let mut shown = 0;
    for part in &app.popup.sections {
        if let Some(part) = section(app, part) {
            if shown > 0 {
                list = list.push(divider());
            }
            list = list.push(part);
            shown += 1;
        }
    }
    if shown == 0 {
        let words = match app.model.link {
            Link::Lost => fl!("server-lost"),
            Link::Up if app.model.printers.is_empty() => fl!("no-printers"),
            Link::Up => fl!("no-jobs"),
            Link::Connecting => String::new(),
        };
        list = list.push(
            container(style::body(words, style::muted))
                .height(Length::Fixed(44.0))
                .center_x(Length::Fill)
                .align_y(Alignment::Center),
        );
    }
    let open = entry(fl!("open-queue"), Message::OpenQueue);
    let settings = entry(
        if app.settings_missing {
            fl!("printer-program-missing")
        } else {
            fl!("add-remove-printers")
        },
        Message::PrinterSettings,
    );
    // Under the printers, so that nothing under the pointer moves.
    let refused = app.popup.said().map(|words| {
        container(style::caption(words.to_owned(), style::warning)).padding([
            sp.space_xxs,
            sp.space_m,
            0,
            sp.space_m,
        ])
    });
    let all = column::with_capacity(5)
        .push(container(widget::scrollable(list)).max_height(tall(app.screens.values().copied())))
        .push_maybe(refused)
        .push(divider())
        .push(open)
        .push(settings)
        .padding([sp.space_xs, 0])
        .width(Length::Fill);
    mouse_area(all)
        .on_enter(Message::Over(true))
        .on_exit(Message::Over(false))
        .into()
}

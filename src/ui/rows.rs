//! The list of jobs. Every row has the same height and the same columns in every state, so
//! that nothing under the pointer moves when a job's state changes.

use chrono::{Local, TimeZone};
use cosmic::iced::{Alignment, Length, Point};
use cosmic::widget::{self, button, column, row};
use cosmic::{Element, theme};
use print_queue_core::words::{JobStatus, job_title};
use print_queue_core::{Job, Printer, job_controls};

use super::app::{App, Message};
use super::style;
use crate::model::{Row, Tab, how_far, progress};
use crate::{fl, format};

pub const ROW: f32 = 60.0;
const STATUS: f32 = 190.0;
const STATUS_NARROW: f32 = 112.0;
const BUTTON: f32 = 32.0;
const AGAIN: f32 = 112.0;

fn kind_icon(job: &Job) -> &'static str {
    match job.format.as_deref() {
        Some("application/pdf") => "application-pdf-symbolic",
        Some(f) if f.starts_with("image/") => "image-x-generic-symbolic",
        _ => "text-x-generic-symbolic",
    }
}

fn icon_button<'a>(name: &'static str, words: String, on_press: Message) -> Element<'a, Message> {
    button::icon(widget::icon::from_name(name).size(16))
        .name(words.clone())
        .tooltip(words)
        .on_press(on_press)
        .into()
}

fn space<'a>(width: f32) -> Element<'a, Message> {
    widget::Space::new().width(Length::Fixed(width)).into()
}

/// "12 pages · 2.4 MB", as far as either is known.
fn about(job: &Job, pages: Option<u32>) -> String {
    let parts = [
        pages.map(|n| fl!("pages", count = n)),
        job.size_bytes.map(format::size),
    ];
    parts.into_iter().flatten().collect::<Vec<_>>().join(" · ")
}

fn status<'a>(job: &Job, printer: &Printer, pages: Option<u32>) -> Element<'a, Message> {
    let (status, done, total) = how_far(job, Some(printer), pages);
    let trouble = matches!(status, JobStatus::Trouble(_) | JobStatus::CannotPrint);
    let words = style::body(
        status.text(total),
        if trouble {
            style::warning
        } else {
            style::plain
        },
    );
    let mut block = column::with_capacity(2).spacing(theme::spacing().space_xxxs);
    block = block.push(words);
    if let Some(part) = progress(status, done, total) {
        block = block.push(style::progress(part, trouble));
    }
    block.into()
}

fn controls<'a>(job: &Job, printer: &Printer) -> Element<'a, Message> {
    let can = job_controls(job, printer);
    let first = if can.release {
        icon_button(
            "media-playback-start-symbolic",
            fl!("release"),
            Message::Release(job.id),
        )
    } else if can.hold {
        icon_button(
            "media-playback-pause-symbolic",
            fl!("hold"),
            Message::Hold(job.id),
        )
    } else {
        space(BUTTON)
    };
    let second = if can.delete {
        icon_button(
            "edit-delete-symbolic",
            fl!("delete"),
            Message::Delete(job.id),
        )
    } else {
        space(BUTTON)
    };
    row::with_capacity(2)
        .spacing(theme::spacing().space_xxs)
        .align_y(Alignment::Center)
        .push(first)
        .push(second)
        .into()
}

/// A page with the sign of a document's kind, for when there is no picture of it.
pub fn sign_page<'a, M: 'a>(job: &Job, height: f32, faint: bool) -> Element<'a, M> {
    let symbol = (height * 0.4).round() as u16;
    let icon = widget::icon(
        widget::icon::from_name(kind_icon(job))
            .size(symbol)
            .handle(),
    );
    style::page(icon.size(symbol), height, faint)
}

/// The end of a finished job's row: "Print again", or its empty place.
fn again<'a>(job: &Job, printer: &Printer) -> Element<'a, Message> {
    if !job_controls(job, printer).print_again {
        return space(AGAIN);
    }
    button::custom(
        widget::container(widget::text::body(fl!("print-again")))
            .center_x(Length::Fill)
            .center_y(Length::Fill),
    )
    .class(theme::Button::Standard)
    .name(fl!("print-again"))
    .width(Length::Fixed(AGAIN))
    .height(Length::Fixed(BUTTON))
    .on_press(Message::PrintAgain(job.id))
    .into()
}

/// How a finished job ended, and when.
fn ended<'a>(job: &Job) -> Element<'a, Message> {
    let status = JobStatus::of(job, None);
    let words = style::body(
        status.text(None),
        if status == JobStatus::Failed {
            style::warning
        } else {
            style::plain
        },
    );
    let when = job
        .completed
        .and_then(|t| Local.timestamp_opt(t, 0).single())
        .map(|then| format::when(&then, &Local::now()));
    column::with_capacity(2)
        .push(words)
        .push_maybe(when.map(|w| style::caption(w, style::muted)))
        .into()
}

/// The row at height `y` of the list's content.
pub fn row_at(y: f32, rows: usize) -> usize {
    ((y / ROW).max(0.0) as usize).min(rows.saturating_sub(1))
}

/// Where the keyboard opens the menu of row `row`.
pub fn menu_point(row: usize) -> Point {
    Point::new(96.0, row as f32 * ROW + ROW * 0.75)
}

/// The row of one job, without what makes it answer the pointer.
fn line<'a>(
    app: &'a App,
    entry: &'a Row,
    printer: &'a Printer,
    handle: bool,
) -> Element<'a, Message> {
    let sp = theme::spacing();
    let job = &entry.job;
    let pages = app.pages(job);
    let text = |live: style::TextStyle| -> style::TextStyle {
        if entry.gone { style::faint } else { live }
    };
    let mut thumb = app.picture(job, 42.0, entry.gone);
    if !entry.gone && app.can_preview(job) {
        thumb = widget::mouse_area(thumb)
            .on_press(Message::Peek(job.id))
            .interaction(cosmic::iced::mouse::Interaction::Pointer)
            .into();
    }
    let past = app.model.tab() == Tab::Finished;
    let grip: Element<'a, Message> = if handle {
        widget::container(
            widget::icon(
                widget::icon::from_name("grip-lines-symbolic")
                    .size(16)
                    .handle(),
            )
            .size(16),
        )
        .width(Length::Fixed(16.0))
        .into()
    } else {
        space(16.0)
    };
    let names = column::with_capacity(2)
        .push(style::line(style::body(job_title(job), text(style::plain))))
        .push(style::line(style::caption(
            about(job, pages),
            text(style::muted),
        )))
        .width(Length::Fill);
    let state = if entry.gone {
        style::body(app.model.ending(job.id).text(None), style::faint).into()
    } else if past {
        ended(job)
    } else {
        status(job, printer, pages)
    };
    let end = match (entry.gone, past) {
        (true, false) => space(2.0 * BUTTON + f32::from(sp.space_xxs)),
        (true, true) => space(AGAIN),
        (false, false) => controls(job, printer),
        (false, true) => again(job, printer),
    };
    let content = row::with_capacity(5)
        .spacing(sp.space_xs)
        .align_y(Alignment::Center)
        .push(grip)
        .push(thumb)
        .push(names)
        .push(widget::container(state).width(Length::Fixed(if app.narrow {
            STATUS_NARROW
        } else {
            STATUS
        })))
        .push(end);
    widget::container(content)
        .padding([0, sp.space_xs])
        .align_y(Alignment::Center)
        .height(Length::Fixed(ROW - 1.0))
        .width(Length::Fill)
        .into()
}

pub fn list<'a>(app: &'a App, printer: &'a Printer) -> Element<'a, Message> {
    let sp = theme::spacing();
    let rows = &app.model.rows;
    let movable = app.model.movable();
    let hovered = app.over_list.then(|| (app.pointer.y / ROW) as usize);
    let dragged = app
        .drag
        .as_ref()
        .filter(|d| d.active)
        .map(|d| (d.id, app.dragged(d.id)));
    let mut all = column::with_capacity(rows.len() + 1);
    let target = row_at(app.pointer.y, rows.len());
    let mut placed = 0;
    let gap = || -> Element<'a, Message> {
        style::row(
            widget::Space::new()
                .width(Length::Fill)
                .height(Length::Fixed(ROW - 1.0)),
            true,
            true,
        )
        .width(Length::Fill)
        .into()
    };
    for (n, entry) in rows.iter().enumerate() {
        let id = entry.job.id;
        if dragged.as_ref().is_some_and(|(_, ids)| ids.contains(&id)) {
            continue;
        }
        if dragged.is_some() && placed == target {
            all = all.push(gap());
        }
        placed += 1;
        let selected = app.model.selected.contains(&id);
        let cursor = app.model.cursor == Some(id);
        let handle = movable.contains(&id) && (selected || hovered == Some(n));
        let rule: Element<'a, Message> = if n == 0 || selected || cursor {
            widget::Space::new().height(Length::Fixed(1.0)).into()
        } else {
            widget::container(style::divider())
                .padding([0, sp.space_xs, 0, sp.space_xxl])
                .into()
        };
        let inner = style::row(line(app, entry, printer, handle), selected, cursor);
        let mut area = widget::mouse_area(column::with_capacity(2).push(rule).push(inner));
        if !entry.gone {
            area = area
                .on_press(Message::RowPress(id))
                .on_right_press(Message::RowMenu(id));
        }
        all = all.push(area);
    }
    if dragged.is_some() && target >= placed {
        all = all.push(gap());
    }
    let mut content: Element<'a, Message> = all.width(Length::Fill).into();
    if let Some((id, _)) = dragged
        && let Some(entry) = rows.iter().find(|r| r.job.id == id)
    {
        let above = (app.pointer.y - ROW / 2.0).max(0.0);
        let carried = column::with_capacity(2)
            .push(widget::Space::new().height(Length::Fixed(above)))
            .push(style::lifted(line(app, entry, printer, true)));
        content = cosmic::iced::widget::stack![content, carried].into();
    }
    let area = widget::mouse_area(content).on_move(Message::Pointer);
    let mut over = widget::popover(area);
    if let Some(menu) = &app.menu {
        over = over
            .popup(super::view::row_menu(app, menu.cursor))
            .position(widget::popover::Position::Point(menu.at))
            .on_close(Message::CloseMenu);
    }
    widget::scrollable(over)
        .id(app.list_id.clone())
        .on_scroll(Message::Scrolled)
        .height(Length::Fill)
        .into()
}

/// A drag this close to the top or bottom of the list, or past it, scrolls.
const EDGE: f32 = 20.0;
/// How far one step of that scrolling goes.
const STEP: f32 = 12.0;

/// How far to scroll for a drag at height `y` of a list that lies from `top` to `bottom`.
pub fn edge_scroll(y: f32, top: f32, bottom: f32) -> f32 {
    if y < top + EDGE {
        -STEP
    } else if y > bottom - EDGE {
        STEP
    } else {
        0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_drag_scrolls_at_the_edges_and_past_them() {
        let scroll = |y| edge_scroll(y, 100.0, 400.0);
        assert_eq!(scroll(250.0), 0.0);
        assert_eq!(scroll(121.0), 0.0);
        assert_eq!(scroll(119.0), -STEP);
        assert_eq!(scroll(40.0), -STEP);
        assert_eq!(scroll(379.0), 0.0);
        assert_eq!(scroll(381.0), STEP);
        assert_eq!(scroll(900.0), STEP);
    }
}

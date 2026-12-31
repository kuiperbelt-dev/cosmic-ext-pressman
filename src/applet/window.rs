//! The small window that opens by itself while something of the person's prints: a surface of
//! the layer shell in the corner by the panel, which never takes the keyboard.

use cosmic::applet::cosmic_panel_config::PanelAnchor;
use cosmic::iced::core::window;
use cosmic::iced::platform_specific::runtime::wayland::layer_surface::{
    IcedMargin, IcedOutput, SctkLayerSurfaceSettings,
};
use cosmic::iced::platform_specific::shell::commands::layer_surface::{
    Anchor, KeyboardInteractivity, Layer, destroy_layer_surface, get_layer_surface,
};
use cosmic::iced::{Alignment, Border, Length, Limits};
use cosmic::widget::{self, button, column, container, mouse_area, row};
use cosmic::{Element, Theme, app::Task, theme};
use pressman_core::Printer;
use pressman_core::words::{JobStatus, PrinterStatus};

use super::view::{Place, line};
use super::{Applet, Message};
use crate::model::how_far;
use crate::popup::Section;
use crate::ui::style;
use crate::words::{job_status, printer_status};
use crate::{fl, icons, small::Done};

const WIDTH: f32 = 420.0;

pub fn open(id: window::Id, anchor: PanelAnchor) -> Task<Message> {
    // On the panel's edge, at its right or lower end. The panel's own strip is left to it.
    let corner = match anchor {
        PanelAnchor::Top => Anchor::TOP | Anchor::RIGHT,
        PanelAnchor::Bottom | PanelAnchor::Right => Anchor::BOTTOM | Anchor::RIGHT,
        PanelAnchor::Left => Anchor::BOTTOM | Anchor::LEFT,
    };
    let gap = i32::from(theme::spacing().space_xs);
    get_layer_surface(SctkLayerSurfaceSettings {
        id,
        layer: Layer::Top,
        keyboard_interactivity: KeyboardInteractivity::None,
        anchor: corner,
        // The screen the person works on, which may not be the one of this applet's panel.
        output: IcedOutput::Active,
        namespace: "pressman-printing".into(),
        margin: IcedMargin {
            top: gap,
            right: gap,
            bottom: gap,
            left: gap,
        },
        size: None,
        exclusive_zone: 0,
        size_limits: Limits::NONE.min_width(1.0).min_height(1.0),
        input_zone: None,
    })
}

pub fn close(id: window::Id) -> Task<Message> {
    destroy_layer_surface(id)
}

fn header<'a>(title: String) -> Element<'a, Message> {
    let sp = theme::spacing();
    let close = button::icon(widget::icon::from_name("window-close-symbolic").size(16))
        .name(fl!("close"))
        .on_press(Message::SmallClose);
    row::with_capacity(3)
        .spacing(sp.space_xs)
        .align_y(Alignment::Center)
        .push(widget::icon(icons::app()).size(sp.space_m))
        .push(widget::text::heading(title).width(Length::Fill))
        .push(close)
        .into()
}

/// The printer's name, and its trouble, the page it is on, or its state.
fn printer_line<'a>(app: &Applet, printer: &'a Printer, section: &Section) -> Element<'a, Message> {
    let sp = theme::spacing();
    let status = PrinterStatus::of(printer);
    let trouble = matches!(
        status,
        PrinterStatus::Trouble(_) | PrinterStatus::NotConnected
    );
    let page = section.rows.iter().filter(|r| !r.gone).find_map(|r| {
        let pages = app.pictures.pages(&r.job);
        let (status, done, total) = how_far(&r.job, Some(printer), pages);
        (matches!(status, JobStatus::Printing { .. }) && done > 0)
            .then(|| job_status(status, total))
    });
    let state = match page {
        Some(page) if !trouble => page,
        _ => printer_status(status),
    };
    row::with_capacity(2)
        .spacing(sp.space_xs)
        .align_y(Alignment::Center)
        .padding([0, sp.space_xxs])
        .push(style::line(widget::text::heading(printer.title.as_str())).width(Length::Fill))
        .push(style::caption(
            state,
            if trouble {
                style::warning
            } else {
                style::muted
            },
        ))
        .into()
}

fn printing(app: &Applet) -> Element<'_, Message> {
    let sp = theme::spacing();
    let mut list = column::with_capacity(8).spacing(sp.space_xxs);
    for section in app.small.sections() {
        let Some(printer) = app
            .model
            .printers
            .iter()
            .find(|p| p.name == section.printer)
        else {
            continue;
        };
        list = list.push(printer_line(app, printer, section));
        for entry in &section.rows {
            let row = line(app, entry, printer, Place::Window);
            list = list.push(style::card(row).width(Length::Fill));
        }
    }
    let more = app.small.more();
    if more > 0 {
        let words = style::caption(fl!("more", count = more), style::muted);
        list = list.push(container(words).padding([0, sp.space_xxs]));
    }
    list.into()
}

fn printed<'a>(done: &Done) -> Element<'a, Message> {
    let sp = theme::spacing();
    let on = match done.pages {
        Some(pages) => fl!(
            "small-printed-on",
            count = pages,
            printer = done.printer.as_str()
        ),
        None => fl!("small-printed-on-printer", printer = done.printer.as_str()),
    };
    let words = column::with_capacity(2)
        .push(style::line(widget::text::body(done.title.clone())))
        .push(style::line(style::caption(on, style::muted)))
        .width(Length::Fill);
    let check = widget::icon::from_name("object-select-symbolic")
        .size(16)
        .handle();
    row::with_capacity(2)
        .spacing(sp.space_s)
        .align_y(Alignment::Center)
        .padding([sp.space_s, sp.space_xs])
        .push(style::circle(check, false))
        .push(words)
        .into()
}

pub fn view(app: &Applet) -> Element<'_, Message> {
    let sp = theme::spacing();
    let done = app.small.done();
    let title = if done.is_some() {
        fl!("small-printed")
    } else {
        fl!("small-printing")
    };
    let count = match done {
        Some(_) => String::new(),
        None => fl!("jobs", count = app.small.count()),
    };
    let footer = row::with_capacity(2)
        .align_y(Alignment::Center)
        .spacing(sp.space_xs)
        .push(style::caption(count, style::muted).width(Length::Fill))
        .push(button::standard(fl!("small-open")).on_press(Message::SmallOpenQueue));
    let refused = app
        .popup
        .said()
        .map(|words| style::caption(words.to_owned(), style::warning));
    let all = column::with_capacity(4)
        .spacing(sp.space_xs)
        .push(header(title))
        .push(match done {
            Some(done) => printed(done),
            None => printing(app),
        })
        .push_maybe(refused)
        .push(footer);
    let card = container(all)
        .width(Length::Fixed(WIDTH))
        .padding(sp.space_xs)
        .style(|t: &Theme| {
            let cosmic = t.cosmic();
            let mut edge = cosmic::iced::Color::from(cosmic.on_bg_color());
            edge.a = 0.2;
            container::Style {
                background: Some(cosmic::iced::Color::from(cosmic.background(false).base).into()),
                text_color: Some(cosmic.on_bg_color().into()),
                icon_color: Some(cosmic.on_bg_color().into()),
                border: Border {
                    radius: cosmic.corner_radii.radius_m.into(),
                    width: 1.0,
                    color: edge,
                },
                ..Default::default()
            }
        });
    let over = mouse_area(card)
        .on_enter(Message::SmallOver(true))
        .on_exit(Message::SmallOver(false));
    widget::autosize::autosize(over, widget::Id::new("pressman-printing")).into()
}

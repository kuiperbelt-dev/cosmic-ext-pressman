//! Looks, all from the theme.

use cosmic::iced::{Border, Color, Length};
use cosmic::widget::{self, container};
use cosmic::{Element, Theme, theme};

fn faded(color: impl Into<Color>, alpha: f32) -> Color {
    let mut color = color.into();
    color.a = alpha;
    color
}

fn text_style(color: Color) -> cosmic::iced::widget::text::Style {
    cosmic::iced::widget::text::Style {
        color: Some(color),
        ..Default::default()
    }
}

pub fn muted(t: &Theme) -> cosmic::iced::widget::text::Style {
    text_style(faded(t.cosmic().on_bg_color(), 0.7))
}

pub fn warning(t: &Theme) -> cosmic::iced::widget::text::Style {
    text_style(t.cosmic().warning_text_color().into())
}

pub fn plain(t: &Theme) -> cosmic::iced::widget::text::Style {
    text_style(t.cosmic().on_bg_color().into())
}

pub fn accent(t: &Theme) -> cosmic::iced::widget::text::Style {
    text_style(t.cosmic().accent_text_color().into())
}

pub type TextStyle = fn(&Theme) -> cosmic::iced::widget::text::Style;

pub fn body<'a>(
    text: impl Into<std::borrow::Cow<'a, str>> + 'a,
    style: TextStyle,
) -> widget::Text<'a, Theme> {
    widget::text::body(text).class(theme::Text::Custom(style))
}

pub fn caption<'a>(
    text: impl Into<std::borrow::Cow<'a, str>> + 'a,
    style: TextStyle,
) -> widget::Text<'a, Theme> {
    widget::text::caption(text).class(theme::Text::Custom(style))
}

/// One line that loses its middle when there is no room.
pub fn line(text: widget::Text<'_, Theme>) -> widget::Text<'_, Theme> {
    use cosmic::iced::core::text::{Ellipsize, EllipsizeHeightLimit, Wrapping};
    text.wrapping(Wrapping::None)
        .ellipsize(Ellipsize::Middle(EllipsizeHeightLimit::Lines(1)))
}

fn filled(color: Color, text: Option<Color>, radius: [f32; 4]) -> container::Style {
    container::Style {
        background: Some(color.into()),
        text_color: text,
        border: Border {
            radius: radius.into(),
            ..Default::default()
        },
        ..Default::default()
    }
}

/// The words and icon of a button that is filled with the accent color when `suggested`. A
/// button built from parts does not hand its own text color down to them.
pub fn on_button<'a, M: 'a>(
    content: impl Into<Element<'a, M>>,
    suggested: bool,
) -> widget::Container<'a, M, Theme> {
    widget::container(content).style(move |t: &Theme| {
        let on = suggested.then(|| Color::from(t.cosmic().accent_button.on));
        container::Style {
            text_color: on,
            icon_color: on,
            ..Default::default()
        }
    })
}

/// The card the list sits in.
pub fn card<'a, M: 'a>(content: impl Into<Element<'a, M>>) -> widget::Container<'a, M, Theme> {
    widget::container(content).style(|t: &Theme| {
        let cosmic = t.cosmic();
        filled(
            cosmic.primary_container_color().into(),
            Some(cosmic.on_primary_container_color().into()),
            cosmic.corner_radii.radius_s,
        )
    })
}

/// Text of an entry that is off.
pub fn faint(t: &Theme) -> cosmic::iced::widget::text::Style {
    text_style(faded(t.cosmic().on_bg_color(), 0.45))
}

/// A row: tinted when selected, outlined when the keyboard is on it.
pub fn row<'a, M: 'a>(
    content: impl Into<Element<'a, M>>,
    selected: bool,
    cursor: bool,
) -> widget::Container<'a, M, Theme> {
    widget::container(content).style(move |t: &Theme| {
        let cosmic = t.cosmic();
        container::Style {
            background: selected.then(|| faded(cosmic.accent_color(), 0.18).into()),
            border: Border {
                radius: cosmic.corner_radii.radius_s.into(),
                width: if cursor { 2.0 } else { 0.0 },
                color: cosmic.accent_color().into(),
            },
            ..Default::default()
        }
    })
}

/// A row in the hand, over the others.
pub fn lifted<'a, M: 'a>(content: impl Into<Element<'a, M>>) -> Element<'a, M> {
    widget::container(content)
        .style(|t: &Theme| {
            let cosmic = t.cosmic();
            container::Style {
                background: Some(Color::from(cosmic.primary_component_color()).into()),
                border: Border {
                    radius: cosmic.corner_radii.radius_s.into(),
                    width: 1.0,
                    color: faded(cosmic.on_bg_color(), 0.2),
                },
                ..Default::default()
            }
        })
        .into()
}

/// The hairline under a row.
pub fn divider<'a, M: 'a>() -> Element<'a, M> {
    widget::container(widget::Space::new().height(Length::Fixed(1.0)))
        .width(Length::Fill)
        .style(|t: &Theme| filled(faded(t.cosmic().on_bg_color(), 0.08), None, [0.0; 4]))
        .into()
}

/// The round sign beside a printer's name.
pub fn circle<'a, M: 'a>(icon: widget::icon::Handle, trouble: bool) -> Element<'a, M> {
    let symbol = widget::icon(icon).size(20);
    widget::container(symbol)
        .center(Length::Fixed(40.0))
        .style(move |t: &Theme| {
            let cosmic = t.cosmic();
            let (back, text): (Color, Color) = if trouble {
                (
                    faded(cosmic.warning_color(), 0.18),
                    cosmic.warning_text_color().into(),
                )
            } else {
                (
                    faded(cosmic.accent_color(), 0.18),
                    cosmic.accent_text_color().into(),
                )
            };
            let mut style = filled(back, Some(text), [20.0; 4]);
            style.icon_color = Some(text);
            style
        })
        .into()
}

/// A small symbol, amber for trouble.
pub fn sign<'a, M: 'a>(icon: widget::icon::Handle, trouble: bool) -> Element<'a, M> {
    let symbol = widget::icon(icon).size(16);
    widget::container(symbol)
        .style(move |t: &Theme| container::Style {
            icon_color: trouble.then(|| t.cosmic().warning_text_color().into()),
            ..Default::default()
        })
        .into()
}

/// The sign over an empty page.
pub fn big_circle<'a, M: 'a>(icon: &'a str) -> Element<'a, M> {
    let symbol = widget::icon(widget::icon::from_name(icon).size(32).handle()).size(32);
    widget::container(symbol)
        .center(Length::Fixed(72.0))
        .style(|t: &Theme| {
            let on = t.cosmic().on_bg_color();
            let mut style = filled(faded(on, 0.1), None, [36.0; 4]);
            style.icon_color = Some(faded(on, 0.7));
            style
        })
        .into()
}

/// The page a row shows when there is no picture of the document.
pub fn page<'a, M: 'a>(
    content: impl Into<Element<'a, M>>,
    height: f32,
    faint: bool,
) -> Element<'a, M> {
    widget::container(content)
        .center_x(Length::Fixed((height * 0.76).round()))
        .center_y(Length::Fixed(height))
        .style(move |t: &Theme| {
            let cosmic = t.cosmic();
            let alpha = if faint { 0.05 } else { 0.1 };
            let mut style = filled(
                faded(cosmic.on_bg_color(), alpha),
                None,
                cosmic.corner_radii.radius_xs,
            );
            style.icon_color = Some(faded(cosmic.on_bg_color(), if faint { 0.45 } else { 0.8 }));
            style
        })
        .into()
}

/// The bar of a job's progress.
pub fn progress<'a, M: 'a>(part: f32, trouble: bool) -> Element<'a, M> {
    let filled_part = (part.clamp(0.0, 1.0) * 1000.0).round() as u16;
    let piece = move |portion: u16, on: bool| {
        widget::container(widget::Space::new().height(Length::Fixed(6.0)))
            .width(Length::FillPortion(portion.max(1)))
            .style(move |t: &Theme| {
                let cosmic = t.cosmic();
                let color = match (on, trouble) {
                    (true, false) => cosmic.accent_color().into(),
                    (true, true) => cosmic.warning_color().into(),
                    (false, _) => faded(cosmic.on_bg_color(), 0.15),
                };
                filled(color, None, [3.0; 4])
            })
    };
    let mut bar = widget::row::with_capacity(2);
    if filled_part > 0 {
        bar = bar.push(piece(filled_part, true));
    }
    if filled_part < 1000 {
        bar = bar.push(piece(1000 - filled_part, false));
    }
    bar.into()
}

/// How much of a supply is left, in its own color when the printer names one.
pub fn level<'a, M: 'a>(part: f32, color: Option<Color>) -> Element<'a, M> {
    let filled_part = (part.clamp(0.0, 1.0) * 1000.0).round() as u16;
    let piece = move |portion: u16, on: bool| {
        widget::container(widget::Space::new().height(Length::Fixed(8.0)))
            .width(Length::FillPortion(portion.max(1)))
            .style(move |t: &Theme| {
                let on_bg = t.cosmic().on_bg_color();
                let shade = if on {
                    color.unwrap_or_else(|| faded(on_bg, 0.55))
                } else {
                    faded(on_bg, 0.15)
                };
                filled(shade, None, [4.0; 4])
            })
    };
    let mut bar = widget::row::with_capacity(2);
    if filled_part > 0 {
        bar = bar.push(piece(filled_part, true));
    }
    if filled_part < 1000 {
        bar = bar.push(piece(1000 - filled_part, false));
    }
    bar.into()
}

/// A line of the sidebar, tinted when it is the printer on screen.
pub fn side_button<'a, M: Clone + 'static>(
    content: impl Into<Element<'a, M>>,
    selected: bool,
    name: String,
    on_press: M,
) -> Element<'a, M> {
    let sp = theme::spacing();
    widget::button::custom(content)
        .class(theme::Button::ListItem([8.0; 4]))
        .selected(selected)
        .name(name)
        .padding([sp.space_xxs, sp.space_xs])
        .width(Length::Fill)
        .on_press(on_press)
        .into()
}

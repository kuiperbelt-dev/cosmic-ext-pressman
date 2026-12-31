//! The test page: one sheet of the paper a printer is set to, that shows whether it prints as
//! it should. Lengths are PostScript points from the top left.

use chrono::{DateTime, Datelike, Local, Timelike};
use cosmic::cosmic_config::{Config, ConfigGet};
use pressman_core::envelope::paper_size;
use pressman_core::{Client, Error, Kind, Marks, Printer, Sheet, Ticket};
use tiny_skia::{PathBuilder, Rect};

use crate::envelope::draw::{Fonts, Ink, Shape, Text, outline};
use crate::envelope::pdf::{self, Picture};
use crate::{APP_NAME, fl, format};

const INCH: f32 = 72.0;
const CM: f32 = 72.0 / 2.54;
/// The margin of a printer that reports none.
const MARGIN: f32 = 6.0 * CM / 10.0;
/// Paper narrower or shorter than this has room for the essentials only.
const NARROW: f32 = 120.0 * CM / 10.0;
const SHORT: f32 = 150.0 * CM / 10.0;
/// Narrow stock longer than the longest common label is a roll: one label of this is printed.
const LONGEST_LABEL: f32 = 6.0 * INCH;
const ROLL_LABEL_MM: f32 = 100.0;

const BLACK: u8 = 0;
const QUIET: u8 = 68;
const ICON: &[u8] = include_bytes!("../res/dev.kuiperbelt.Pressman.svg");

/// What the page says about its printer.
pub struct Subject {
    pub name: String,
    /// How the printer is connected, where the address tells.
    pub connection: Option<String>,
    pub paper: String,
    pub when: String,
    pub color: bool,
    pub marks: Option<Marks>,
}

/// How a printer at this device address is connected, in the words of the app.
fn connection(address: &str) -> Option<String> {
    let (scheme, rest) = address.split_once(':')?;
    let host = rest.trim_start_matches('/');
    // ipp-usb offers a printer on a cable at an address of this computer.
    let local = host.starts_with("localhost") || host.starts_with("127.");
    match scheme {
        "usb" | "parallel" | "serial" => Some(fl!("found-usb")),
        "smb" => Some(fl!("found-shared")),
        "ipp" | "ipps" | "http" | "https" | "socket" | "lpd" | "dnssd" => Some(if local {
            fl!("found-usb")
        } else if rest.contains("/printers/") {
            fl!("found-shared")
        } else {
            fl!("found-network")
        }),
        _ => None,
    }
}

fn locale_text(item: libc::nl_item) -> String {
    // SAFETY: the locale object is made, read and freed here, and the text is copied before it
    // is freed.
    unsafe {
        let locale = libc::newlocale(libc::LC_TIME_MASK, c"".as_ptr(), std::ptr::null_mut());
        if locale.is_null() {
            return String::new();
        }
        let text = std::ffi::CStr::from_ptr(libc::nl_langinfo_l(item, locale))
            .to_string_lossy()
            .into_owned();
        libc::freelocale(locale);
        text
    }
}

/// `now` in the order of day and month of the person's region, on the desktop's clock.
fn date_and_time(now: DateTime<Local>) -> String {
    let (month, day, year) = (
        now.format("%B").to_string(),
        now.day().to_string(),
        now.year().to_string(),
    );
    let order = locale_text(libc::D_FMT);
    let at = |marks: &[&str]| marks.iter().filter_map(|m| order.find(m)).min();
    let date = match (
        at(&["%y", "%Y", "%F"]),
        at(&["%m", "%b", "%D"]),
        at(&["%d", "%e"]),
    ) {
        (Some(y), Some(m), _) if y < m => now.format("%Y-%m-%d").to_string(),
        (_, Some(m), Some(d)) if d < m => {
            fl!(
                "test-page-date-day-first",
                day = day,
                month = month,
                year = year
            )
        }
        _ => fl!(
            "test-page-date-month-first",
            month = month,
            day = day,
            year = year
        ),
    };
    let military = Config::new("com.system76.CosmicAppletTime", 1)
        .ok()
        .and_then(|c| c.get::<bool>("military_time").ok())
        .unwrap_or_else(|| {
            let format = locale_text(libc::T_FMT);
            ["%H", "%T", "%R", "%k"].iter().any(|m| format.contains(m))
        });
    let time = if military {
        format!("{:02}:{:02}", now.hour(), now.minute())
    } else {
        now.format("%-I:%M %p").to_string()
    };
    fl!("test-page-when", date = date, time = time)
}

/// The page to draw on a sheet: its size, and the name to ask the printer for it by.
fn page_size(sheet: &Sheet, kind: Kind) -> ((f32, f32), String) {
    let (width, height) = paper_size(&sheet.paper).unwrap_or((612.0, 792.0));
    let roll = (width < NARROW || kind == Kind::Label) && height > LONGEST_LABEL;
    if !roll {
        return ((width, height), sheet.paper.clone());
    }
    let mm = |points: f32| (points / CM * 10.0).round();
    let size = format!("{}x{}mm", mm(width), ROLL_LABEL_MM);
    (
        (width, ROLL_LABEL_MM * CM / 10.0),
        format!("custom_{size}_{size}"),
    )
}

/// The page for `printer` as a PDF, and how to send it.
pub fn job(client: &Client, printer: &Printer) -> Result<(Vec<u8>, Ticket), Error> {
    let sheet = client.sheet(&printer.name)?;
    let (size, media) = page_size(&sheet, printer.kind);
    let subject = Subject {
        name: printer.title.clone(),
        connection: printer.address.as_deref().and_then(connection),
        paper: format::paper(&sheet.paper),
        when: date_and_time(Local::now()),
        color: printer.machine.color,
        marks: printer.marks,
    };
    let fonts = Fonts::system(&Fonts::desktop_family());
    let margins = sheet.margins.unwrap_or([MARGIN; 4]);
    let document = render(&fonts, &subject, size, margins);
    let ticket = Ticket {
        media,
        paper_type: sheet.paper_type,
        tray: sheet.tray,
        color: subject.color,
    };
    Ok((document, ticket))
}

/// The page as a PDF. `margins` are those at the top, right, bottom and left.
pub fn render(fonts: &Fonts, subject: &Subject, size: (f32, f32), margins: [f32; 4]) -> Vec<u8> {
    let mut page = Page {
        fonts,
        shapes: Vec::new(),
        icon: None,
    };
    let (width, height) = size;
    let [top, right, bottom, left] = margins;
    let area = Area {
        x: left,
        y: top,
        w: width - left - right,
        h: height - top - bottom,
    };
    page.frame(area, width.min(height));
    if width < NARROW || height < SHORT {
        page.small(subject, area);
    } else {
        // Both sides are inset alike, so that the page is centered on the paper.
        let side = left.max(right) + (width.min(height) * 0.074).min(45.0);
        page.full(subject, size, (side, width - 2.0 * side), (top, bottom));
    }
    pdf::page_with(size, &page.shapes, page.icon.as_ref())
}

/// What the printer can print on.
#[derive(Clone, Copy)]
struct Area {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

#[derive(Clone, Copy, PartialEq)]
enum Align {
    Left,
    Middle,
    Right,
}

#[derive(Clone, Copy)]
struct Style {
    size: f32,
    bold: bool,
    gray: u8,
    align: Align,
}

fn style(size: f32) -> Style {
    Style {
        size,
        bold: false,
        gray: BLACK,
        align: Align::Left,
    }
}

impl Style {
    fn bold(self) -> Style {
        Style { bold: true, ..self }
    }
    fn gray(self, gray: u8) -> Style {
        Style { gray, ..self }
    }
    fn align(self, align: Align) -> Style {
        Style { align, ..self }
    }
}

/// One part of the page under its heading.
#[derive(Clone, Copy, PartialEq)]
enum Section {
    Colors,
    Grays,
    Sharpness,
    Ruler,
    Tips,
}

struct Page<'a> {
    fonts: &'a Fonts,
    shapes: Vec<Shape>,
    icon: Option<Picture>,
}

impl Page<'_> {
    fn wide(&self, text: &str, style: Style) -> f32 {
        self.fonts.width_of(text, style.size, style.bold)
    }

    fn text(&mut self, x: f32, y: f32, text: &str, style: Style) {
        let x = match style.align {
            Align::Left => x,
            Align::Middle => x - self.wide(text, style) / 2.0,
            Align::Right => x - self.wide(text, style),
        };
        let line = Text {
            x,
            y,
            size: style.size,
            bold: style.bold,
            text,
        };
        self.shapes.extend(self.fonts.text(&[line], style.gray));
    }

    /// `text` in the style's size, or smaller down to `least`, and then cut off with an
    /// ellipsis, so that it is no wider than `room`.
    fn fitted(&self, text: &str, mut style: Style, least: f32, room: f32) -> (String, Style) {
        let wide = self.wide(text, style);
        if wide <= room {
            return (text.to_owned(), style);
        }
        style.size = (style.size * room / wide).max(least.min(style.size));
        let mut cut: String = text.to_owned();
        let mut shown = cut.clone();
        while self.wide(&shown, style) > room && cut.pop().is_some() {
            shown = format!("{}…", cut.trim_end());
        }
        (shown, style)
    }

    fn line_of(&mut self, x: f32, y: f32, text: &str, style: Style, least: f32, room: f32) {
        let (text, style) = self.fitted(text, style, least, room);
        self.text(x, y, &text, style);
    }

    fn filled(&mut self, x: f32, y: f32, w: f32, h: f32, ink: Ink) {
        if let Some(rect) = Rect::from_xywh(x, y, w, h) {
            self.shapes.push(Shape {
                path: PathBuilder::from_rect(rect),
                ink,
            });
        }
    }

    /// A line through `points`.
    fn stroke(&mut self, points: &[(f32, f32)], width: f32, gray: u8) {
        let mut path = PathBuilder::new();
        for (i, &(x, y)) in points.iter().enumerate() {
            if i == 0 {
                path.move_to(x, y);
            } else {
                path.line_to(x, y);
            }
        }
        if let Some(path) = path.finish() {
            self.shapes.push(Shape {
                path,
                ink: Ink::Line {
                    gray,
                    width,
                    dashed: false,
                },
            });
        }
    }

    /// The frame at the printer's margins, with a mark in each corner.
    fn frame(&mut self, a: Area, paper: f32) {
        // The lines lie inside the printable area with their whole width.
        let (x, y) = (a.x + 0.4, a.y + 0.4);
        let (r, b) = (a.x + a.w - 0.4, a.y + a.h - 0.4);
        self.shapes
            .push(outline(x, y, r - x, b - y, BLACK, 0.75, false));
        let s = (paper / 420.0).clamp(0.25, 1.0);
        for (x, y, sx, sy) in [
            (x, y, 1.0, 1.0),
            (r, y, -1.0, 1.0),
            (x, b, 1.0, -1.0),
            (r, b, -1.0, -1.0),
        ] {
            let (near, far) = (6.0 * s, 22.5 * s);
            self.stroke(
                &[
                    (x + sx * near, y + sy * far),
                    (x + sx * near, y + sy * near),
                    (x + sx * far, y + sy * near),
                ],
                1.9 * s.max(0.6),
                BLACK,
            );
        }
    }

    fn picture_of_app(&mut self, x: f32, y: f32, side: f32) {
        let Ok(tree) = usvg::Tree::from_data(ICON, &usvg::Options::default()) else {
            return;
        };
        // 300 dots to the inch.
        let pixels = (side / INCH * 300.0).round() as u32;
        let Some(mut map) = tiny_skia::Pixmap::new(pixels, pixels) else {
            return;
        };
        map.fill(tiny_skia::Color::WHITE);
        let scale = pixels as f32 / tree.size().width();
        resvg::render(
            &tree,
            tiny_skia::Transform::from_scale(scale, scale),
            &mut map.as_mut(),
        );
        self.icon = Some(Picture {
            at: (x, y),
            side,
            pixels,
            rgb: map
                .data()
                .chunks_exact(4)
                .flat_map(|p| [p[0], p[1], p[2]])
                .collect(),
        });
    }

    /// Name, connection, paper and time, beside the icon. Returns where it ends.
    fn header(&mut self, subject: &Subject, (x, width): (f32, f32), top: f32) -> f32 {
        let s = (width / 486.0).clamp(0.7, 1.0);
        let side = 57.0 * s;
        self.picture_of_app(x + width - side, top, side);
        let room = width - side - 12.0;
        let name = style(25.5 * s).bold();
        self.line_of(x, top + 31.5 * s, &subject.name, name, 14.0, room);
        let info = style((10.5 * s).max(8.5)).gray(QUIET);
        let paper = subject.paper.as_str();
        let when = subject.when.as_str();
        let whole = match &subject.connection {
            Some(how) => fl!(
                "test-page-head",
                connection = how.as_str(),
                paper = paper,
                when = when
            ),
            None => fl!("test-page-head-unconnected", paper = paper, when = when),
        };
        let mut y = top + 51.0 * s;
        if self.wide(&whole, info) <= room {
            self.text(x, y, &whole, info);
        } else {
            let first = match &subject.connection {
                Some(how) => format!("{how} · {paper}"),
                None => paper.to_owned(),
            };
            self.line_of(x, y, &first, info, 7.0, room);
            y += info.size * 1.35;
            self.line_of(x, y, when, info, 7.0, room);
        }
        (top + side).max(y + 3.0)
    }

    /// A heading with what to look for at its right, or below where both do not fit. Returns
    /// the height from the top of the heading to where the section's drawing starts.
    fn heading(&mut self, (x, width): (f32, f32), y: f32, title: &str, hint: &str) -> f32 {
        let big = style(12.0).bold();
        let small = style(9.4).gray(QUIET);
        self.line_of(x, y + 12.0, title, big, 8.0, width);
        if self.wide(title, big) + 12.0 + self.wide(hint, small) <= width {
            self.text(x + width, y + 12.0, hint, small.align(Align::Right));
            22.5
        } else {
            self.line_of(x, y + 24.0, hint, small, 6.5, width);
            34.5
        }
    }

    /// Cyan, magenta, yellow and black, and all hues between. `k` scales the bars' height.
    fn colors(&mut self, col: (f32, f32), y: f32, k: f32) -> f32 {
        let (x, width) = col;
        let top = y + self.heading(
            col,
            y,
            &fl!("test-page-colors"),
            &fl!("test-page-colors-hint"),
        );
        let w = (width - 3.0 * 9.0) / 4.0;
        let h = 43.5 * k;
        let inks = [
            (fl!("test-page-cyan"), [0x00, 0xa7, 0xe1]),
            (fl!("test-page-magenta"), [0xe5, 0x00, 0x7e]),
            (fl!("test-page-yellow"), [0xff, 0xe6, 0x00]),
            (fl!("test-page-black"), [0, 0, 0]),
        ];
        for (i, (name, rgb)) in inks.into_iter().enumerate() {
            let left = x + i as f32 * (w + 9.0);
            self.filled(left, top, w, h, Ink::Color(rgb));
            self.line_of(left, top + h + 13.5, &name, style(9.4), 6.0, w);
        }
        let hues = top + h + 25.5;
        let n = 72;
        let step = width / n as f32;
        for i in 0..n {
            let w = if i + 1 < n { step + 0.4 } else { step };
            let ink = Ink::Color(hue(i as f32 * 360.0 / n as f32));
            self.filled(x + i as f32 * step, hues, w, 19.5 * k, ink);
        }
        hues + 19.5 * k - y
    }

    /// Eleven steps from white to black, `h` high.
    fn steps(&mut self, (x, width): (f32, f32), y: f32, h: f32, labels: bool) -> f32 {
        let w = width / 11.0;
        for i in 0..11_u32 {
            let left = x + i as f32 * w;
            let gray = (255.0 * (1.0 - i as f32 / 10.0)).round() as u8;
            self.filled(left, y, w, h, Ink::Fill(gray));
            self.shapes.push(outline(left, y, w, h, BLACK, 0.4, false));
            if labels {
                let percent = fl!("test-page-percent", number = (i * 10_u32));
                let small = style(8.25).gray(QUIET).align(Align::Middle);
                let (percent, small) = self.fitted(&percent, small, 5.0, w - 1.0);
                self.text(left + w / 2.0, y + h + 12.0, &percent, small);
            }
        }
        h + if labels { 14.0 } else { 0.0 }
    }

    fn grays(&mut self, col: (f32, f32), y: f32, h: f32) -> f32 {
        let top = y + self.heading(
            col,
            y,
            &fl!("test-page-grays"),
            &fl!("test-page-grays-hint"),
        );
        let used = self.steps(col, top, h, true);
        top + used - y
    }

    /// Fine lines, a star and small text.
    fn sharpness(&mut self, col: (f32, f32), y: f32, k: f32) -> f32 {
        let (x, width) = col;
        let title = fl!("test-page-sharpness");
        let top = y + self.heading(col, y, &title, &fl!("test-page-sharpness-hint")) + 1.5;
        let samples: Vec<(f32, String)> = [6.0, 8.0, 10.0, 12.0]
            .into_iter()
            .map(|size| (size, fl!("test-page-point", points = (size as u32))))
            .collect();
        let widest = samples
            .iter()
            .map(|(size, text)| self.wide(text, style(*size)))
            .fold(0.0, f32::max);
        let count = if width >= 400.0 { 12 } else { 8 };
        let apart = if width >= 400.0 { 16.5 } else { 11.0 };
        let weights = [0.26, 0.52, 1.05];
        let lines: f32 = weights.iter().map(|w| count as f32 * w * 4.0 + apart).sum();
        let tall = 57.0 * k;
        let star = 29.0 * k;
        let with_star = lines + 2.0 * star + 14.0 + widest <= width;
        let beside = lines + widest <= width;
        let mut at = x;
        for weight in weights {
            for i in 0..count {
                let line = at + i as f32 * weight * 4.0 + weight / 2.0;
                self.stroke(&[(line, top), (line, top + tall)], weight, BLACK);
            }
            at += count as f32 * weight * 4.0 + apart;
        }
        // Where the text goes below, the star has the room beside the lines.
        if with_star || !beside {
            let (cx, cy) = (at + star, top + tall / 2.0);
            for i in 0..48 {
                let (sin, cos) = (i as f32 * 7.5).to_radians().sin_cos();
                let at = |r: f32| (cx + r * cos, cy + r * sin);
                self.stroke(&[at(star * 0.18), at(star)], 0.65, BLACK);
            }
            at += 2.0 * star + 14.0;
        }
        let (text_x, mut baseline, height) = if beside {
            (at, top + 6.75, tall.max(54.0))
        } else {
            (x, top + tall + 14.0, tall + 66.0)
        };
        for (size, text) in &samples {
            self.line_of(
                text_x,
                baseline,
                text,
                style(*size),
                *size,
                x + width - text_x,
            );
            baseline += size + 5.25;
        }
        top + height - y
    }

    /// Inches above and centimeters below the line, or centimeters alone where `both` is off.
    /// Returns how far it goes above and below the line.
    fn scales(&mut self, (x, width): (f32, f32), line: f32, both: bool) -> (f32, f32) {
        let inch_word = fl!("test-page-inches");
        let cm_word = fl!("test-page-centimeters");
        let small = style(8.0).gray(QUIET);
        let unit = self.wide(&inch_word, small).max(self.wide(&cm_word, small)) + 12.0;
        let room = width - unit;
        let inches = if both { (room / INCH).floor() } else { 0.0 };
        let long = if inches > 0.0 { inches * INCH } else { room };
        let centimeters = (long / CM).floor();
        let end = long.max(centimeters * CM);
        if centimeters < 1.0 {
            return (0.0, 0.0);
        }
        self.stroke(&[(x, line), (x + end, line)], 0.9, BLACK);
        if inches > 0.0 {
            for i in 0..=(inches as u32 * 8) {
                let at = x + i as f32 * INCH / 8.0;
                let up = if i % 8 == 0 {
                    15.0
                } else if i % 4 == 0 {
                    10.0
                } else {
                    5.0
                };
                self.stroke(&[(at, line), (at, line - up)], 0.75, BLACK);
                if i % 8 == 0 {
                    let number = (i / 8).to_string();
                    self.text(at + 3.0, line - 9.0, &number, style(9.0));
                }
            }
            self.text(x + end + 9.0, line, &inch_word, small);
        }
        for i in 0..=(centimeters as u32 * 10) {
            let at = x + i as f32 * CM / 10.0;
            let down = if i % 10 == 0 {
                12.0
            } else if i % 5 == 0 {
                8.0
            } else {
                4.5
            };
            self.stroke(&[(at, line), (at, line + down)], 0.5, BLACK);
            if i % 10 == 0 {
                let number = (i / 10).to_string();
                self.text(at + 2.2, line + 18.0, &number, style(8.0));
            }
        }
        let beside = if inches > 0.0 {
            line + 17.0
        } else {
            line + 3.0
        };
        self.text(x + end + 9.0, beside, &cm_word, small);
        (if inches > 0.0 { 16.0 } else { 0.5 }, 19.0)
    }

    fn ruler(&mut self, col: (f32, f32), y: f32) -> f32 {
        let top = y + self.heading(col, y, &fl!("test-page-size"), &fl!("test-page-size-hint"));
        let (_, below) = self.scales(col, top + 16.0, true);
        top + 16.0 + below - y
    }

    /// What can be done about what looks wrong.
    fn tips(&mut self, col: (f32, f32), y: f32, subject: &Subject) -> f32 {
        let (x, width) = col;
        self.stroke(&[(x, y), (x + width, y)], 0.75, 187);
        let title = fl!("test-page-wrong");
        self.line_of(x, y + 21.0, &title, style(12.0).bold(), 8.0, width);
        let cut = (fl!("test-page-cut"), fl!("test-page-check-paper"));
        let tips = match subject.marks {
            Some(Marks::Ink) => vec![
                (
                    if subject.color {
                        fl!("test-page-stripes")
                    } else {
                        fl!("test-page-gaps")
                    },
                    fl!("test-page-clean-head"),
                ),
                cut,
                (fl!("test-page-crooked"), fl!("test-page-align")),
            ],
            Some(Marks::Toner) => vec![
                (fl!("test-page-pale"), fl!("test-page-toner-low")),
                cut,
                (fl!("test-page-smudges"), fl!("test-page-drum")),
            ],
            None => vec![cut],
        };
        let widest = |page: &Page, style: Style, pick: fn(&(String, String)) -> &str| {
            tips.iter()
                .map(|t| page.wide(pick(t), style))
                .fold(0.0, f32::max)
        };
        let problem = widest(self, style(9.75).bold(), |t| &t.0);
        let advice = widest(self, style(9.75), |t| &t.1);
        // Two columns, in type no smaller than 7.5 points.
        let scale = (width / (problem + advice + 12.0)).min(1.0);
        let mut at = y + 40.5;
        if scale >= 7.5 / 9.75 {
            let size = 9.75 * scale;
            let second = x + (196.5 * width / 486.0).max(problem * scale + 12.0);
            let second = second.min(x + width - advice * scale);
            for (problem, advice) in &tips {
                self.text(x, at, problem, style(size).bold());
                self.text(second, at, advice, style(size));
                at += 16.5 * scale;
            }
        } else {
            for (problem, advice) in &tips {
                self.line_of(x, at, problem, style(8.5).bold(), 6.0, width);
                self.line_of(x, at + 11.0, advice, style(8.5), 6.0, width);
                at += 26.0;
            }
        }
        at - 12.0 - y
    }

    fn section(
        &mut self,
        which: Section,
        subject: &Subject,
        col: (f32, f32),
        y: f32,
        k: f32,
    ) -> f32 {
        match which {
            Section::Colors => self.colors(col, y, k),
            Section::Grays => {
                let h = if subject.color { 30.0 } else { 52.5 };
                self.grays(col, y, h * k)
            }
            Section::Sharpness => self.sharpness(col, y, k),
            Section::Ruler => self.ruler(col, y),
            Section::Tips => self.tips(col, y, subject),
        }
    }

    fn full(
        &mut self,
        subject: &Subject,
        (_, height): (f32, f32),
        col: (f32, f32),
        (top, bottom): (f32, f32),
    ) {
        let (x, width) = col;
        let header_top = top + (width * 0.07).min(34.5);
        let start = self.header(subject, col, header_top);
        let foot = height - bottom - 21.0;
        self.line_of(
            x,
            foot,
            &fl!("test-page"),
            style(9.75).gray(QUIET),
            6.0,
            width / 2.0,
        );
        let name = style(9.75).bold().align(Align::Right);
        self.text(x + width, foot, APP_NAME, name);
        let room = foot - 16.0 - start;

        let mut sections = vec![
            Section::Colors,
            Section::Grays,
            Section::Sharpness,
            Section::Ruler,
            Section::Tips,
        ];
        if !subject.color {
            sections.remove(0);
        }
        let large = height > 900.0;
        let scales: &[f32] = if large {
            &[1.6, 1.4, 1.2, 1.0, 0.85, 0.7, 0.55]
        } else {
            &[1.0, 0.85, 0.7, 0.55]
        };
        const LEAST_GAP: f32 = 9.0;
        // The largest drawings that fit; where none do, a part is left out.
        let (k, used) = loop {
            let measured = scales.iter().map(|&k| {
                let mark = self.shapes.len();
                let used: f32 = sections
                    .iter()
                    .map(|&s| self.section(s, subject, col, 0.0, k))
                    .sum();
                self.shapes.truncate(mark);
                (k, used)
            });
            let gaps = sections.len() as f32 * LEAST_GAP;
            let mut measured = measured.peekable();
            let fits = measured.find(|(_, used)| used + gaps <= room);
            if let Some(fits) = fits {
                break fits;
            }
            let dropped = [Section::Tips, Section::Sharpness, Section::Colors]
                .into_iter()
                .find(|s| sections.contains(s));
            match dropped {
                Some(dropped) => sections.retain(|&s| s != dropped),
                None => break (0.55, 0.0),
            }
        };
        let widest_gap = if large {
            40.0
        } else if subject.color {
            19.5
        } else {
            43.5
        };
        let gap = ((room - used) / sections.len() as f32).clamp(LEAST_GAP, widest_gap);
        let mut y = start + gap;
        for which in sections {
            y += self.section(which, subject, col, y, k) + gap;
        }
    }

    /// A label or a slip: name, paper, grays and a short ruler.
    fn small(&mut self, subject: &Subject, a: Area) {
        let pad = (a.w.min(a.h) * 0.08).clamp(3.0, 12.0);
        let (x, width) = (a.x + pad, a.w - 2.0 * pad);
        let room = a.h - 2.0 * pad;
        let s = (room / 130.0).min(width / 160.0).clamp(0.55, 1.2);
        let name = 14.0 * s;
        let paper = (8.0 * s).max(5.0);
        let mut y = a.y + pad + name;
        let style_of_name = style(name).bold();
        self.line_of(x, y, &subject.name, style_of_name, 6.0, width);
        y += paper * 1.5;
        self.line_of(x, y, &subject.paper, style(paper).gray(QUIET), 4.0, width);
        y += 5.0 * s;
        let both = room >= 100.0;
        let ruler = if both { 35.0 } else { 20.0 };
        let left = a.y + a.h - pad - y;
        let labels = width >= 200.0 && left > ruler + 40.0;
        let extra = if labels { 14.0 } else { 0.0 };
        let gray = (left - ruler - extra - 5.0 * s).clamp(6.0, 72.0);
        y += self.steps((x, width), y, gray, labels);
        y += 5.0 * s + if both { 16.0 } else { 0.5 };
        self.scales((x, width), y, both);
    }
}

/// The full color at `degrees` of the color wheel.
fn hue(degrees: f32) -> [u8; 3] {
    // hsl(degrees, 95%, 52%).
    let (s, l) = (0.95_f32, 0.52_f32);
    let a = s * l.min(1.0 - l);
    let channel = |n: f32| {
        let k = (n + degrees / 30.0) % 12.0;
        let v = l - a * (k - 3.0).min(9.0 - k).clamp(-1.0, 1.0);
        (v * 255.0).round() as u8
    };
    [channel(0.0), channel(8.0), channel(4.0)]
}

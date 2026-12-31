//! An envelope as outlines, in points from its top left. The preview, the printed page and the
//! test sheet are all made of these, so they cannot differ.

use std::sync::Arc;

use pressman_core::envelope::{Block, Layout, Turn};
use tiny_skia::{Path, PathBuilder, Rect, Transform};
use usvg::fontdb;

/// How an outline is inked. Gray runs from 0, black, to 255, white.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Ink {
    Fill(u8),
    /// Red, green and blue. Envelopes have none.
    Color([u8; 3]),
    Line {
        gray: u8,
        width: f32,
        dashed: bool,
    },
}

#[derive(Clone, Debug)]
pub struct Shape {
    pub path: Path,
    pub ink: Ink,
}

/// The fonts of the system, with the one the desktop uses for text. Other fonts fill in for
/// letters it does not have.
#[derive(Clone)]
pub struct Fonts {
    db: Arc<fontdb::Database>,
    family: String,
}

fn escaped(text: &str) -> String {
    text.chars()
        .filter(|&c| !c.is_control())
        .fold(String::new(), |mut out, c| {
            match c {
                '&' => out.push_str("&amp;"),
                '<' => out.push_str("&lt;"),
                '>' => out.push_str("&gt;"),
                '"' => out.push_str("&quot;"),
                // Not allowed in XML at all.
                '\u{fffe}' | '\u{ffff}' => {}
                c => out.push(c),
            }
            out
        })
}

/// The font for a letter the chosen one does not have: an upright, regular face that has it, Noto
/// Sans and DejaVu Sans first. Those join the letters of the scripts that join them, which the
/// first face that merely has the letter may not.
fn fallback() -> usvg::FallbackSelectionFn<'static> {
    let any = usvg::FontResolver::default_fallback_selector();
    Box::new(move |c, tried, db| {
        let rank = |face: &fontdb::FaceInfo| {
            let family = face.families.first().map_or("", |f| f.0.as_str());
            ["Noto Sans", "Noto Naskh", "DejaVu Sans"]
                .iter()
                .position(|known| family.starts_with(known))
        };
        let preferred = db
            .faces()
            .filter(|face| {
                face.style == fontdb::Style::Normal && face.weight == fontdb::Weight::NORMAL
            })
            .filter(|face| !tried.contains(&face.id))
            .filter_map(|face| Some((rank(face)?, face.families.first()?.0.clone(), face.id)))
            .collect::<Vec<_>>();
        let mut preferred = preferred;
        // The plainest family first: "Noto Sans Arabic" before "Noto Sans Arabic UI".
        preferred.sort_by(|a, b| (a.0, a.1.len(), &a.1).cmp(&(b.0, b.1.len(), &b.1)));
        preferred
            .into_iter()
            .map(|(_, _, id)| id)
            .find(|&id| has(db, id, c))
            .or_else(|| any(c, tried, db))
    })
}

/// Whether the face has a glyph for `c`.
fn has(db: &fontdb::Database, id: fontdb::ID, c: char) -> bool {
    db.with_face_data(id, |data, index| {
        ttf_parser::Face::parse(data, index).is_ok_and(|face| face.glyph_index(c).is_some())
    })
    .unwrap_or(false)
}

/// A line of text with its left end at `x` and its baseline at `y`.
pub struct Text<'a> {
    pub x: f32,
    pub y: f32,
    pub size: f32,
    pub bold: bool,
    pub text: &'a str,
}

fn outlines(group: &usvg::Group, out: &mut Vec<Path>) {
    for node in group.children() {
        match node {
            usvg::Node::Group(group) => outlines(group, out),
            usvg::Node::Path(path) => {
                if let Some(path) = path.data().clone().transform(path.abs_transform()) {
                    out.push(path);
                }
            }
            usvg::Node::Text(text) => outlines(text.flattened(), out),
            // Letters that are pictures have no outline to print.
            usvg::Node::Image(_) => {}
        }
    }
}

impl Fonts {
    /// The family the desktop uses for text.
    pub fn desktop_family() -> String {
        match cosmic::font::default().family {
            cosmic::iced::font::Family::Name(name) => name.to_owned(),
            _ => "Noto Sans".to_owned(),
        }
    }

    /// Reads the list of fonts, which takes a moment.
    pub fn system(family: &str) -> Fonts {
        let mut db = fontdb::Database::new();
        db.load_system_fonts();
        db.set_sans_serif_family(family);
        Fonts {
            db: Arc::new(db),
            family: family.to_owned(),
        }
    }

    fn tree(&self, texts: &[Text]) -> Option<usvg::Tree> {
        let mut svg =
            String::from(r#"<svg xmlns="http://www.w3.org/2000/svg" width="2000" height="2000">"#);
        let family = escaped(&self.family).replace('\'', "");
        for t in texts {
            svg.push_str(&format!(
                r#"<text x="{}" y="{}" font-size="{}" font-weight="{}" font-family="'{family}', sans-serif" xml:space="preserve">{}</text>"#,
                t.x,
                t.y,
                t.size,
                if t.bold { 700 } else { 400 },
                escaped(t.text)
            ));
        }
        svg.push_str("</svg>");
        let options = usvg::Options {
            fontdb: self.db.clone(),
            font_resolver: usvg::FontResolver {
                select_font: usvg::FontResolver::default_font_selector(),
                select_fallback: fallback(),
            },
            ..Default::default()
        };
        usvg::Tree::from_str(&svg, &options).ok()
    }

    /// How wide `text` is in `size`.
    pub fn width(&self, text: &str, size: f32) -> f32 {
        self.width_of(text, size, false)
    }

    pub fn width_of(&self, text: &str, size: f32, bold: bool) -> f32 {
        let line = Text {
            bold,
            x: 0.0,
            y: 1000.0,
            size,
            text,
        };
        let Some(tree) = self.tree(&[line]) else {
            return 0.0;
        };
        match tree.root().children().first() {
            Some(usvg::Node::Text(text)) => text.bounding_box().right().max(0.0),
            _ => 0.0,
        }
    }

    pub fn text(&self, texts: &[Text], gray: u8) -> Vec<Shape> {
        let mut paths = Vec::new();
        if let Some(tree) = self.tree(texts) {
            outlines(tree.root(), &mut paths);
        }
        paths
            .into_iter()
            .map(|path| Shape {
                path,
                ink: Ink::Fill(gray),
            })
            .collect()
    }

    fn block(&self, block: &Block) -> Vec<Shape> {
        let texts: Vec<Text> = block
            .lines
            .iter()
            .enumerate()
            .map(|(i, text)| Text {
                x: block.x,
                // The middle of a line's capitals is at the middle of its row.
                y: block.y + block.line * i as f32 + block.line / 2.0 + block.size * 0.35,
                size: block.size,
                bold: false,
                text,
            })
            .collect();
        self.text(&texts, 0)
    }

    /// What is printed: the two addresses.
    pub fn addresses(&self, layout: &Layout) -> Vec<Shape> {
        let mut shapes = self.block(&layout.from);
        shapes.extend(self.block(&layout.to));
        shapes
    }

    /// The box where the stamp goes, with `word` in it. Shown on screen, never printed.
    pub fn stamp(&self, width: f32, word: &str) -> Vec<Shape> {
        let (w, h, margin) = STAMP;
        let x = width - margin - w;
        let mut shapes = vec![outline(x, margin, w, h, 150, 1.2, true)];
        let size = 9.0;
        let text = Text {
            x: x + (w - self.width(word, size)).max(0.0) / 2.0,
            y: margin + h / 2.0 + 3.0,
            size,
            bold: false,
            text: word,
        };
        shapes.extend(self.text(&[text], 110));
        shapes
    }
}

/// The width and height of a stamp and its distance from the envelope's edges.
const STAMP: (f32, f32, f32) = (50.0, 60.0, 22.0);

/// A made-up stamp for the test sheet: a planet with a ring, dark enough to be seen through the
/// paper, inside a dotted edge.
fn made_up_stamp(width: f32) -> Vec<Shape> {
    let (w, h, margin) = STAMP;
    let (x, y) = (width - margin - w, margin);
    let mut shapes = Vec::new();
    let mut add = |path: Option<Path>, ink| {
        if let Some(path) = path {
            shapes.push(Shape { path, ink });
        }
    };
    let dot = |x, y, radius| PathBuilder::from_circle(x, y, radius);
    let step = 5.0;
    for i in 0..=(w / step) as u32 {
        let x = x + i as f32 * step;
        add(dot(x, y, 1.0), Ink::Fill(0));
        add(dot(x, y + h, 1.0), Ink::Fill(0));
    }
    for i in 1..(h / step) as u32 {
        let y = y + i as f32 * step;
        add(dot(x, y, 1.0), Ink::Fill(0));
        add(dot(x + w, y, 1.0), Ink::Fill(0));
    }
    let field = Rect::from_xywh(x + 5.0, y + 5.0, w - 10.0, h - 10.0);
    add(field.map(PathBuilder::from_rect), Ink::Fill(0));
    let (cx, cy) = (x + w / 2.0, y + h / 2.0);
    let ring = Rect::from_xywh(cx - 17.0, cy - 5.0, 34.0, 10.0)
        .and_then(PathBuilder::from_oval)
        .and_then(|oval| oval.transform(Transform::from_rotate_at(-20.0, cx, cy)));
    let line = |gray, width| Ink::Line {
        gray,
        width,
        dashed: false,
    };
    add(ring, line(255, 2.0));
    add(dot(cx, cy, 10.0), Ink::Fill(255));
    // The ring's near half passes before the planet.
    let mut near = PathBuilder::new();
    near.move_to(cx - 17.0, cy);
    near.cubic_to(cx - 17.0, cy + 6.7, cx + 17.0, cy + 6.7, cx + 17.0, cy);
    let near = near
        .finish()
        .and_then(|path| path.transform(Transform::from_rotate_at(-20.0, cx, cy)));
    add(near.clone(), line(0, 4.5));
    add(near, line(255, 2.0));
    for (dx, dy) in [(-13.0, -18.0), (11.0, -20.0), (14.0, 17.0), (-10.0, 20.0)] {
        add(dot(cx + dx, cy + dy, 1.1), Ink::Fill(255));
    }
    shapes
}

/// A rectangle's edge.
pub fn outline(x: f32, y: f32, w: f32, h: f32, gray: u8, width: f32, dashed: bool) -> Shape {
    let rect = Rect::from_xywh(x, y, w.max(1.0), h.max(1.0)).expect("a rectangle with sides");
    Shape {
        path: PathBuilder::from_rect(rect),
        ink: Ink::Line {
            gray,
            width,
            dashed,
        },
    }
}

/// `shapes` through the transform `[a b c d e f]`.
pub fn placed(shapes: Vec<Shape>, [a, b, c, d, e, f]: [f32; 6]) -> Vec<Shape> {
    let transform = Transform::from_row(a, b, c, d, e, f);
    shapes
        .into_iter()
        .filter_map(|s| {
            Some(Shape {
                path: s.path.transform(transform)?,
                ink: s.ink,
            })
        })
        .collect()
}

/// The sheet of plain paper that shows how a printer feeds: the envelope drawn across its
/// middle, turned as [`Turn::TEST`], with its edge and a stamp.
pub fn test_sheet(fonts: &Fonts, layout: &Layout, (sheet_w, sheet_h): (f32, f32)) -> Vec<Shape> {
    let (width, height) = (layout.width, layout.height);
    let mut drawn = vec![outline(0.0, 0.0, width, height, 0, 1.5, false)];
    drawn.extend(fonts.addresses(layout));
    drawn.extend(made_up_stamp(width));
    let [a, b, c, d, e, f] = Turn::TEST.matrix((width, height));
    let (dx, dy) = ((sheet_w - height) / 2.0, (sheet_h - width) / 2.0);
    placed(drawn, [a, b, c, d, e + dx, f + dy])
}

fn fill(pixels: &mut tiny_skia::Pixmap, path: &Path, [r, g, b]: [u8; 3], scaled: Transform) {
    let mut paint = tiny_skia::Paint {
        anti_alias: true,
        ..Default::default()
    };
    paint.set_color_rgba8(r, g, b, 255);
    pixels.fill_path(path, &paint, tiny_skia::FillRule::Winding, scaled, None);
}

/// The shapes on white, or on `paper`, at `scale` pixels to a point: width, height and RGBA.
pub fn raster(
    shapes: &[Shape],
    (width, height): (f32, f32),
    scale: f32,
    paper: [u8; 3],
) -> Option<(u32, u32, Vec<u8>)> {
    let (w, h) = ((width * scale).round(), (height * scale).round());
    let mut pixels = tiny_skia::Pixmap::new(w as u32, h as u32)?;
    pixels.fill(tiny_skia::Color::from_rgba8(
        paper[0], paper[1], paper[2], 255,
    ));
    let scaled = Transform::from_scale(scale, scale);
    for shape in shapes {
        let mut paint = tiny_skia::Paint {
            anti_alias: true,
            ..Default::default()
        };
        match shape.ink {
            Ink::Fill(gray) => fill(&mut pixels, &shape.path, [gray; 3], scaled),
            Ink::Color(rgb) => fill(&mut pixels, &shape.path, rgb, scaled),
            Ink::Line {
                gray,
                width,
                dashed,
            } => {
                paint.set_color_rgba8(gray, gray, gray, 255);
                let stroke = tiny_skia::Stroke {
                    width,
                    dash: dashed
                        .then(|| tiny_skia::StrokeDash::new(vec![3.0, 3.0], 0.0))
                        .flatten(),
                    ..Default::default()
                };
                pixels.stroke_path(&shape.path, &paint, &stroke, scaled, None);
            }
        }
    }
    Some((w as u32, h as u32, pixels.take()))
}

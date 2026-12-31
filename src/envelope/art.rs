//! The pictures of paper going into a printer, as SVG. The printer, the paper and the envelope
//! are drawings of real things and keep their colors in every theme.

use std::fmt::Write;

use pressman_core::envelope::{Corner, End, Feed, Lie, Side, Slot};

/// The size of the pictures of a printer.
pub const SCENE: (f32, f32) = (440.0, 372.0);
/// The size of the pictures of a printed test sheet.
pub const HELD: (f32, f32) = (140.0, 136.0);

/// What lies in a printer's slot.
#[derive(Clone, Copy)]
pub enum Sheet {
    Envelope(Lie),
    /// A sheet of plain paper.
    Blank,
    /// The same with the person's X at the end that goes in last.
    Marked,
}

const SHADES: &str = r##"<defs>
<linearGradient id="top" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#a5aeb7"/><stop offset="1" stop-color="#8b959f"/></linearGradient>
<linearGradient id="body" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#77818b"/><stop offset="1" stop-color="#545d66"/></linearGradient>
<linearGradient id="tray" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#3c434a"/><stop offset="1" stop-color="#5f6872"/></linearGradient>
<linearGradient id="rest" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#8f99a3"/><stop offset="1" stop-color="#616a74"/></linearGradient>
<linearGradient id="hole" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#0c0e10"/><stop offset="1" stop-color="#23282d"/></linearGradient>
<linearGradient id="paper" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#ffffff"/><stop offset="1" stop-color="#edeef0"/></linearGradient>
<linearGradient id="manila" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#f6ecd2"/><stop offset="1" stop-color="#e9dbb8"/></linearGradient>
<linearGradient id="flap" x1="0" y1="0" x2="1" y2="0"><stop offset="0" stop-color="#efe2c0"/><stop offset="1" stop-color="#dfcfa6"/></linearGradient>
<linearGradient id="shade" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#000" stop-opacity=".38"/><stop offset="1" stop-color="#000" stop-opacity="0"/></linearGradient>
</defs>"##;

/// The outline of the printer's parts.
const EDGE: &str = r##"stroke="#444c54" stroke-width="1.5" stroke-linejoin="round""##;
const MANILA: &str = r##"fill="url(#manila)" stroke="#a58f5c" stroke-width="1.5""##;
/// The outline of a small envelope.
const FOLD: &str = r##"stroke="#a58f5c" stroke-width="1.2" stroke-linejoin="round""##;
const PEN: &str = r##"stroke="#2b56c6""##;

/// The middle of every picture of a printer.
const MIDDLE: f32 = 220.0;

/// The paper on the picture: at `far`, its height there and half its width, and the same at
/// `near`.
struct Quad {
    far: (f32, f32),
    near: (f32, f32),
    /// The paper lies flat with its leading end away, turned by 180 degrees from how it stands
    /// upright with that end down.
    turned: bool,
}

impl Quad {
    /// Half the paper's width at a height of the picture.
    fn half(&self, y: f32) -> f32 {
        let along = (y - self.far.0) / (self.near.0 - self.far.0);
        self.far.1 + (self.near.1 - self.far.1) * along
    }

    /// A point of the paper, `u` across and `v` down it as it stands upright with its leading
    /// end down.
    fn at(&self, (u, v): (f32, f32)) -> (f32, f32) {
        let (u, v) = if self.turned {
            (1.0 - u, 1.0 - v)
        } else {
            (u, v)
        };
        let y = self.far.0 + (self.near.0 - self.far.0) * v;
        (MIDDLE + (2.0 * u - 1.0) * self.half(y), y)
    }

    fn drawn(&self, out: &mut String, element: &str, points: &[(f32, f32)], style: &str) {
        let _ = write!(out, r#"<{element} points=""#);
        for &point in points {
            let (x, y) = self.at(point);
            let _ = write!(out, "{x:.1},{y:.1} ");
        }
        let _ = write!(
            out,
            r#"" stroke-linecap="round" stroke-linejoin="round" {style}/>"#
        );
    }

    fn area(&self, out: &mut String, points: &[(f32, f32)], style: &str) {
        self.drawn(out, "polygon", points, style);
    }

    fn rect(&self, out: &mut String, (u0, v0): (f32, f32), (u1, v1): (f32, f32), style: &str) {
        self.area(out, &[(u0, v0), (u1, v0), (u1, v1), (u0, v1)], style);
    }

    fn line(&self, out: &mut String, points: &[(f32, f32)], style: &str) {
        self.drawn(out, "polyline", points, &format!(r#"fill="none" {style}"#));
    }
}

fn draw_sheet(out: &mut String, quad: &Quad, sheet: Sheet) {
    const WHOLE: [(f32, f32); 4] = [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)];
    let ((y0, h0), (y1, h1)) = (quad.far, quad.near);
    let _ = write!(
        out,
        r##"<polygon points="{},{} {},{} {},{} {},{}" fill="#000" fill-opacity=".22"/>"##,
        MIDDLE - h0 + 5.0,
        y0 + 5.0,
        MIDDLE + h0 + 7.0,
        y0 + 5.0,
        MIDDLE + h1 + 9.0,
        y1 + 7.0,
        MIDDLE - h1 + 5.0,
        y1 + 7.0
    );
    match sheet {
        Sheet::Blank | Sheet::Marked => {
            let paper = r##"fill="url(#paper)" stroke="#9aa3ad" stroke-width="1.5""##;
            quad.area(out, &WHOLE, paper);
            if matches!(sheet, Sheet::Marked) {
                let pen = format!(r#"{PEN} stroke-width="7""#);
                quad.line(out, &[(0.41, 0.045), (0.59, 0.165)], &pen);
                quad.line(out, &[(0.59, 0.045), (0.41, 0.165)], &pen);
            }
        }
        Sheet::Envelope(lie) if lie.front => {
            quad.area(out, &WHOLE, MANILA);
            for (u, length) in [(0.60, 0.30), (0.47, 0.25), (0.34, 0.20)] {
                let ink = r##"stroke="#39404a" stroke-width="3.6""##;
                quad.line(out, &[(u, 0.40), (u, 0.40 + length)], ink);
            }
            for (u, length) in [(0.88, 0.15), (0.78, 0.12)] {
                let ink = r##"stroke="#7d8590" stroke-width="2.4""##;
                quad.line(out, &[(u, 0.06), (u, 0.06 + length)], ink);
            }
            // The stamp, white around its picture.
            let white = r##"fill="#fff" stroke="#a58f5c" stroke-width="1""##;
            quad.rect(out, (0.66, 0.85), (0.93, 0.96), white);
            quad.rect(out, (0.70, 0.863), (0.89, 0.947), r##"fill="#d5483f""##);
            quad.area(
                out,
                &[(0.74, 0.88), (0.85, 0.905), (0.74, 0.93)],
                r##"fill="#fff" fill-opacity=".85""##,
            );
        }
        Sheet::Envelope(_) => {
            // The seams, the flap over its shadow with the fold at the left of the upright back,
            // and where the stamp is on the other side.
            quad.area(out, &WHOLE, MANILA);
            quad.line(
                out,
                &[(1.0, 0.0), (0.52, 0.5), (1.0, 1.0)],
                r##"stroke="#c4b07c" stroke-width="1.5""##,
            );
            quad.area(
                out,
                &[(0.04, 0.0), (0.66, 0.44), (0.66, 0.56), (0.04, 1.0)],
                r##"fill="#000" fill-opacity=".13""##,
            );
            quad.area(
                out,
                &[
                    (0.0, 0.0),
                    (0.60, 0.44),
                    (0.64, 0.5),
                    (0.60, 0.56),
                    (0.0, 1.0),
                ],
                r##"fill="url(#flap)" stroke="#a58f5c" stroke-width="1.5""##,
            );
            quad.rect(
                out,
                (0.07, 0.85),
                (0.34, 0.96),
                r##"fill="none" stroke="#b0443c" stroke-width="2" stroke-dasharray="4 3""##,
            );
        }
    }
}

/// The digits of the numbered points, as strokes around a center, so that no font is needed.
const DIGITS: [&str; 3] = [
    "M-3 -3L1 -6L1 6",
    "M-4 -3C-3 -7 4 -7 4 -3C4 0 -2 3 -4 6L4 6",
    "M-4 -5C0 -8 5 -5 3 -2C2 0 0 0 -1 0C1 0 4 0 4 3C4 7 -1 7 -4 5",
];

/// A numbered point and the place it is about: `at` and `to`.
type Point = ((f32, f32), (f32, f32));

fn point(out: &mut String, number: usize, (at, to): Point, (accent, on_accent): (&str, &str)) {
    let ((x, y), (to_x, to_y)) = (at, to);
    let _ = write!(
        out,
        r##"<path d="M{to_x} {to_y}L{x} {y}" stroke="{accent}" stroke-width="2"/><circle cx="{to_x}" cy="{to_y}" r="3.5" fill="{accent}"/>
<circle cx="{x}" cy="{y}" r="13" fill="{accent}"/>
<path transform="translate({x} {y})" d="{}" fill="none" stroke="{on_accent}" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"/>"##,
        DIGITS[number - 1]
    );
}

fn arrow(out: &mut String, (x, y): (f32, f32), down: bool, size: f32, accent: &str) {
    let turn = if down { 0 } else { 180 };
    let _ = write!(
        out,
        r##"<path transform="translate({x} {y}) rotate({turn}) scale({size})" d="M-6 -24h12v24h11L0 20L-17 0h11z" fill="{accent}" stroke="#fff" stroke-opacity=".55" stroke-width="1.5" stroke-linejoin="round"/>"##
    );
}

/// The two guides against the paper's sides, between two heights of the picture.
fn guides(out: &mut String, quad: &Quad, from: f32, to: f32) {
    let (a, b) = (quad.half(from), quad.half(to));
    for side in [-1.0, 1.0] {
        let x = |half: f32| MIDDLE + side * half;
        let _ = write!(
            out,
            r##"<path d="M{:.1} {from}L{:.1} {from}L{:.1} {to}L{:.1} {to}z" fill="#d3d9df" stroke="#5a636c"/>"##,
            x(a),
            x(a + 11.0),
            x(b + 14.0),
            x(b)
        );
    }
}

/// The printer's small screen and its light.
fn panel(out: &mut String, x: f32, y: f32, accent: &str) {
    let _ = write!(
        out,
        r##"<rect x="{x}" y="{y}" width="58" height="26" rx="4" fill="#15191d"/><rect x="{}" y="{}" width="34" height="16" rx="2" fill="{accent}" fill-opacity=".35"/><circle cx="{}" cy="{}" r="3" fill="{accent}"/>"##,
        x + 5.0,
        y + 5.0,
        x + 48.0,
        y + 13.0
    );
}

fn rear(out: &mut String, sheet: Sheet, accent: &str) {
    let envelope = matches!(sheet, Sheet::Envelope(_));
    let half = if envelope { 45.0 } else { 93.0 };
    let quad = Quad {
        far: (if envelope { 12.0 } else { 4.0 }, half),
        near: (if envelope { 224.0 } else { 238.0 }, half),
        turned: false,
    };
    let _ = write!(
        out,
        r##"<path d="M124 62q1-10 11-10h170q10 0 11 10l12 172H112z" fill="url(#rest)" {EDGE}/><path d="M150 70v150M290 70v150" stroke="#444c54" stroke-opacity=".5" stroke-width="2"/>"##
    );
    draw_sheet(out, &quad, sheet);
    guides(out, &quad, 150.0, 226.0);
    before_rear(out, half, envelope);
    panel(out, 78.0, 262.0, accent);
    if envelope {
        arrow(out, (142.0, 122.0), true, 1.0, accent);
        arrow(out, (298.0, 122.0), true, 1.0, accent);
    } else {
        arrow(out, (MIDDLE, 122.0), true, 1.5, accent);
    }
}

/// The body before a feed at the back, with the paper's end in the opening on its top.
fn before_rear(out: &mut String, half: f32, envelope: bool) {
    let end = if envelope { "#cdbf9b" } else { "#c9cdd2" };
    let _ = write!(
        out,
        r##"<path d="M76 222h288l20 26H56z" fill="url(#top)" {EDGE}/><path d="M108 226h224l4 9H104z" fill="url(#hole)"/>
<rect x="{}" y="223" width="{}" height="8" fill="{end}"/>
<path d="M56 248h328v72q0 16-16 16H72q-16 0-16-16z" fill="url(#body)" {EDGE}/>
<rect x="112" y="300" width="216" height="15" rx="4" fill="url(#hole)"/><path d="M120 316h200l16 34q2 6-5 6H109q-7 0-5-6z" fill="url(#tray)" {EDGE}/>"##,
        MIDDLE - half,
        2.0 * half
    );
}

/// The slot stands out by the accent, over the closed drawer that is not meant.
fn front(out: &mut String, sheet: Sheet, accent: &str) {
    let _ = write!(
        out,
        r##"<path d="M96 8h248q8 0 12 7l18 31H66l18-31q4-7 12-7z" fill="url(#top)" {EDGE}/><path d="M132 18h176l8 18H124z" fill="#6c7680"/>
<path d="M66 46h308v220H66z" fill="url(#body)" {EDGE}/>
<rect x="96" y="100" width="248" height="22" rx="6" fill="url(#hole)" stroke="{accent}" stroke-width="3"/>
<path d="M58 270h324v72q0 10-10 10H68q-10 0-10-10z" fill="url(#body)" stroke="#2f363c" stroke-width="2.5"/><rect x="170" y="318" width="100" height="14" rx="7" fill="url(#hole)"/>"##
    );
    panel(out, 300.0, 56.0, accent);
    let near = if matches!(sheet, Sheet::Envelope(_)) {
        (262.0, 64.0)
    } else {
        (258.0, 128.0)
    };
    let quad = Quad {
        far: (112.0, if near.1 < 100.0 { 48.0 } else { 98.0 }),
        near,
        turned: true,
    };
    draw_sheet(out, &quad, sheet);
    guides(out, &quad, 122.0, 160.0);
    out.push_str(r##"<rect x="108" y="106" width="224" height="34" fill="url(#shade)"/>"##);
    match sheet {
        // Beside the envelope, away from the point about the flap.
        Sheet::Envelope(lie) => {
            let x = if lie.front { 326.0 } else { 114.0 };
            arrow(out, (x, 226.0), false, 1.0, accent);
        }
        _ => arrow(out, (MIDDLE, 186.0), false, 1.35, accent),
    }
}

fn tray(out: &mut String, sheet: Sheet, accent: &str) {
    let envelope = matches!(sheet, Sheet::Envelope(_));
    let _ = write!(
        out,
        r##"<path d="M96 8h248q8 0 12 7l18 31H66l18-31q4-7 12-7z" fill="url(#top)" {EDGE}/><path d="M132 18h176l8 18H124z" fill="#6c7680"/>
<path d="M66 46h308v92H66z" fill="url(#body)" {EDGE}/><rect x="106" y="88" width="228" height="10" rx="4" fill="url(#hole)"/><rect x="92" y="112" width="256" height="28" fill="url(#hole)"/>
<path d="M96 126h248l40 204H56z" fill="#2b3137" {EDGE}/><path d="M106 126h228l34 194H72z" fill="url(#tray)"/>"##
    );
    panel(out, 300.0, 56.0, accent);
    let quad = if envelope {
        Quad {
            far: (122.0, 48.0),
            near: (284.0, 66.0),
            turned: true,
        }
    } else {
        Quad {
            far: (122.0, 100.0),
            near: (304.0, 137.0),
            turned: true,
        }
    };
    draw_sheet(out, &quad, sheet);
    guides(out, &quad, 180.0, 238.0);
    let _ = write!(
        out,
        r##"<rect x="96" y="112" width="248" height="34" fill="url(#shade)"/><path d="M52 322h336v22q0 10-10 10H62q-10 0-10-10z" fill="url(#body)" {EDGE}/><rect x="176" y="331" width="88" height="11" rx="5" fill="url(#hole)"/>"##
    );
    if envelope {
        arrow(out, (322.0, 262.0), false, 1.0, accent);
    } else {
        arrow(out, (MIDDLE, 212.0), false, 1.6, accent);
    }
}

/// Where the numbered points stand: about the side that is seen, about the flap, on the side of
/// its fold, and about the guides.
fn places(slot: Slot, lie: Lie) -> [Point; 3] {
    let flap_left = matches!(lie.stamp, Corner::TopLeft | Corner::BottomLeft);
    let pair = |left: Point, right: Point| {
        if flap_left {
            (right, left)
        } else {
            (left, right)
        }
    };
    match slot {
        Slot::Rear => {
            let (side, flap) = pair(
                ((84.0, 40.0), (190.0, 72.0)),
                ((360.0, 40.0), (250.0, 72.0)),
            );
            [side, flap, ((394.0, 176.0), (270.0, 190.0))]
        }
        Slot::Front => {
            let (_, flap) = pair(
                ((34.0, 236.0), (170.0, 228.0)),
                ((406.0, 236.0), (270.0, 228.0)),
            );
            let side = ((34.0, 176.0), (196.0, 182.0));
            [side, flap, ((406.0, 120.0), (286.0, 146.0))]
        }
        Slot::Tray => {
            let (side, flap) = pair(
                ((34.0, 200.0), (172.0, 206.0)),
                ((406.0, 200.0), (268.0, 206.0)),
            );
            let guides = if flap_left {
                ((34.0, 262.0), (154.0, 226.0))
            } else {
                ((406.0, 262.0), (286.0, 226.0))
            };
            [side, flap, guides]
        }
    }
}

/// A printer seen at `slot` with `sheet` going in. `points` are the accent color and the one
/// on it, for the numbered points; without them the picture has none.
pub fn printer(slot: Slot, sheet: Sheet, accent: &str, points: Option<(&str, &str)>) -> Vec<u8> {
    let (w, h) = SCENE;
    let mut out = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="0 0 {w} {h}">{SHADES}"#
    );
    match slot {
        Slot::Rear => rear(&mut out, sheet, accent),
        Slot::Front => front(&mut out, sheet, accent),
        Slot::Tray => tray(&mut out, sheet, accent),
    }
    if let (Some(colors), Sheet::Envelope(lie)) = (points, sheet) {
        for (at, place) in places(slot, lie).into_iter().enumerate() {
            point(&mut out, at + 1, place, colors);
        }
    }
    out.push_str("</svg>");
    out.into_bytes()
}

/// A printed envelope held with the flap at the top: the print on its front or on the flap
/// side, upright or upside down. The flap stands open where the front is seen.
pub fn printed(front: bool, upright: bool) -> Vec<u8> {
    let (w, h) = HELD;
    let flap = if front {
        format!(r##"<path d="M10 50L64 20Q70 17 76 20L130 50z" fill="url(#flap)" {FOLD}/>"##)
    } else {
        String::new()
    };
    let seams = if front {
        String::new()
    } else {
        format!(
            r##"<path d="M10 112L58 80M130 112L82 80" fill="none" stroke="#c4b07c"/><path d="M10 50L64 84Q70 88 76 84L130 50z" fill="url(#flap)" {FOLD}/>"##
        )
    };
    let turn = if upright { "" } else { "rotate(180 70 81)" };
    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="0 0 {w} {h}">{SHADES}
<path d="M13 54h120v62H13z" fill="#000" fill-opacity=".2"/>{flap}<rect x="10" y="50" width="120" height="62" rx="1.5" fill="url(#manila)" {FOLD}/>{seams}
<g transform="{turn}"><path d="M70 82h36M70 90h30M70 98h24" stroke="#333a42" stroke-width="3" stroke-linecap="round"/><path d="M17 58h20M17 64h15" stroke="#333a42" stroke-width="2" stroke-linecap="round"/><rect x="112" y="55" width="12" height="14" fill="#d5483f"/></g></svg>"##
    )
    .into_bytes()
}

/// The test sheet in the person's hands, with their X at the top: what `feed` would have
/// printed on it, the envelope down the middle of the sheet.
pub fn sheet(feed: Feed) -> Vec<u8> {
    let back = feed.side == Side::Back;
    let (ink, dash) = if back {
        ("#b7bcc2", r#" stroke-dasharray="3 2.5""#)
    } else {
        ("#333a42", "")
    };
    let mirror = if back {
        "translate(140 0) scale(-1 1)"
    } else {
        ""
    };
    let turn = if feed.stamp == End::Top {
        "rotate(180 70 66)"
    } else {
        ""
    };
    let (w, h) = HELD;
    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="0 0 {w} {h}">{SHADES}
<path d="M23 9h100v122H23z" fill="#000" fill-opacity=".2"/><rect x="20" y="5" width="100" height="122" rx="1.5" fill="url(#paper)" stroke="#9aa3ad"/>
<g transform="{mirror}"><g transform="{turn}"><g fill="none" stroke="{ink}" stroke-linecap="round"{dash}><rect x="48" y="17" width="44" height="98" rx="1" stroke-width="1.6"/>
<path d="M74 52v28M68 52v23M62 52v18" stroke-width="2.6"/><path d="M87 23v15M82 23v12" stroke-width="2"/></g><rect x="77" y="98" width="11" height="13" fill="{ink}"/></g></g>
<path d="M63 10l14 14M77 10l-14 14" {PEN} stroke-width="3.4" stroke-linecap="round"/></svg>"##
    )
    .into_bytes()
}

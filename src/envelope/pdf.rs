//! A PDF of one page made of outlines, and of pictures where there are any. Text is in it as
//! shapes, so it needs no fonts and reads the same on every printer.

use std::fmt::Write;

use tiny_skia::{PathSegment, Point};

use super::draw::{Ink, Shape};

/// The content stream, on a page `height` high. The shapes' y grows downward, a PDF's upward.
fn content(shapes: &[Shape], height: f32) -> String {
    let mut out = String::new();
    let at = |p: Point| format!("{:.2} {:.2}", p.x, height - p.y);
    for shape in shapes {
        let paint = match shape.ink {
            Ink::Fill(gray) => {
                let _ = writeln!(out, "{:.3} g", f32::from(gray) / 255.0);
                "f"
            }
            Ink::Color(rgb) => {
                let [r, g, b] = rgb.map(|c| f32::from(c) / 255.0);
                let _ = writeln!(out, "{r:.3} {g:.3} {b:.3} rg");
                "f"
            }
            Ink::Line {
                gray,
                width,
                dashed,
            } => {
                let dash = if dashed { "[3 3]" } else { "[]" };
                let _ = writeln!(
                    out,
                    "{:.3} G {width:.2} w {dash} 0 d",
                    f32::from(gray) / 255.0
                );
                "S"
            }
        };
        let mut from = Point::zero();
        for segment in shape.path.segments() {
            match segment {
                PathSegment::MoveTo(p) => {
                    let _ = writeln!(out, "{} m", at(p));
                    from = p;
                }
                PathSegment::LineTo(p) => {
                    let _ = writeln!(out, "{} l", at(p));
                    from = p;
                }
                // PDF has no curve with one control point: the same curve with two.
                PathSegment::QuadTo(c, p) => {
                    let toward = |a: Point| {
                        Point::from_xy(a.x + (c.x - a.x) * 2.0 / 3.0, a.y + (c.y - a.y) * 2.0 / 3.0)
                    };
                    let _ = writeln!(out, "{} {} {} c", at(toward(from)), at(toward(p)), at(p));
                    from = p;
                }
                PathSegment::CubicTo(a, b, p) => {
                    let _ = writeln!(out, "{} {} {} c", at(a), at(b), at(p));
                    from = p;
                }
                PathSegment::Close => out.push_str("h\n"),
            }
        }
        out.push_str(paint);
        out.push('\n');
    }
    out
}

/// Red, green and blue pixels, placed with their top left at `at`, `side` points square.
pub struct Picture {
    pub at: (f32, f32),
    pub side: f32,
    pub pixels: u32,
    pub rgb: Vec<u8>,
}

/// A page `width` by `height` points with the shapes on it.
pub fn page(size: (f32, f32), shapes: &[Shape]) -> Vec<u8> {
    page_with(size, shapes, None)
}

/// [`page`] with a picture over the shapes.
pub fn page_with(
    (width, height): (f32, f32),
    shapes: &[Shape],
    picture: Option<&Picture>,
) -> Vec<u8> {
    let mut content = content(shapes, height);
    let mut resources = String::new();
    if let Some(p) = picture {
        let _ = writeln!(
            content,
            "q {side:.2} 0 0 {side:.2} {x:.2} {y:.2} cm /Im0 Do Q",
            side = p.side,
            x = p.at.0,
            y = height - p.at.1 - p.side
        );
        resources.push_str("/XObject << /Im0 5 0 R >>");
    }
    let mut objects = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {width:.2} {height:.2}] /Resources << {resources} >> /Contents 4 0 R >>"
        )
        .into_bytes(),
        format!(
            "<< /Length {} >>\nstream\n{content}\nendstream",
            content.len()
        )
        .into_bytes(),
    ];
    if let Some(p) = picture {
        let mut object = format!(
            "<< /Type /XObject /Subtype /Image /Width {n} /Height {n} /ColorSpace /DeviceRGB /BitsPerComponent 8 /Length {} >>\nstream\n",
            p.rgb.len(),
            n = p.pixels
        )
        .into_bytes();
        object.extend_from_slice(&p.rgb);
        object.extend_from_slice(b"\nendstream");
        objects.push(object);
    }
    let mut out = b"%PDF-1.4\n".to_vec();
    let mut offsets = Vec::with_capacity(objects.len());
    for (i, object) in objects.iter().enumerate() {
        offsets.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n", i + 1).as_bytes());
        out.extend_from_slice(object);
        out.extend_from_slice(b"\nendobj\n");
    }
    let xref = out.len();
    let count = objects.len() + 1;
    let mut tail = format!("xref\n0 {count}\n0000000000 65535 f \n");
    for offset in offsets {
        let _ = writeln!(tail, "{offset:010} 00000 n ");
    }
    let _ = write!(
        tail,
        "trailer\n<< /Size {count} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n"
    );
    out.extend_from_slice(tail.as_bytes());
    out
}

#[cfg(test)]
mod tests {
    use pressman_core::envelope::{Turn, layout};

    use super::*;
    use crate::envelope::draw::{Fonts, placed};

    #[test]
    fn a_printed_envelope_has_its_own_size_and_its_addresses_in_place() {
        let fonts = Fonts::system("Noto Sans");
        let measure = |t: &str, size| fonts.width(t, size);
        // A #10 envelope: From at (28, 22), To at (356, 131) with rows 21.6 high.
        let envelope = (684.0, 297.0);
        let set = layout(
            envelope,
            "Bo Ray\n2 Elm Rd",
            "Ann Lee\n4 Oak St\nAda",
            &measure,
        );
        let turned = placed(fonts.addresses(&set), Turn::Right.matrix(envelope));
        let pdf = String::from_utf8(page((297.0, 684.0), &turned)).unwrap();
        assert!(pdf.contains("/MediaBox [0 0 297.00 684.00]"));
        // Turned to the right, a point (x, y) of the envelope is at (297 - y, 684 - x) in the
        // PDF, counted from the bottom left.
        let (mut from, mut to) = (0, 0);
        for line in pdf
            .lines()
            .filter(|l| l.ends_with(" m") || l.ends_with(" l"))
        {
            let mut numbers = line.split(' ').map(|n| n.parse::<f32>().unwrap_or(0.0));
            let (u, v) = (numbers.next().unwrap(), numbers.next().unwrap());
            if v > 342.0 {
                // From: y 22 to 52, x 28 to under 100.
                assert!(
                    (245.0..=275.0).contains(&u) && (570.0..=657.0).contains(&v),
                    "{line}"
                );
                from += 1;
            } else {
                // To: y 131 to 196, x 356 to under 440.
                assert!(
                    (101.0..=166.0).contains(&u) && (240.0..=329.0).contains(&v),
                    "{line}"
                );
                to += 1;
            }
        }
        assert!(from > 20 && to > 20, "{from} {to}");
    }
}

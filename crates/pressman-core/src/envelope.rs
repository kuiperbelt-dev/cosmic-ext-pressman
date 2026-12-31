//! An envelope as data: the sizes, where the addresses go, and how the page is turned for the
//! printer. Lengths are PostScript points; an envelope lies with its long side across, and y
//! grows downward.

use crate::ppd::points;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Number10,
    A7,
    A2,
    Monarch,
    Number6,
    Dl,
    C5,
    C6,
    B5,
}

impl Kind {
    pub const ALL: [Kind; 9] = [
        Kind::Number10,
        Kind::A7,
        Kind::A2,
        Kind::Monarch,
        Kind::Number6,
        Kind::Dl,
        Kind::C5,
        Kind::C6,
        Kind::B5,
    ];

    /// The IPP media name of the size.
    pub fn media(self) -> &'static str {
        match self {
            Kind::Number10 => "na_number-10_4.125x9.5in",
            Kind::A7 => "na_a7_5.25x7.25in",
            Kind::A2 => "na_a2_4.375x5.75in",
            Kind::Monarch => "na_monarch_3.875x7.5in",
            Kind::Number6 => "na_personal_3.625x6.5in",
            Kind::Dl => "iso_dl_110x220mm",
            Kind::C5 => "iso_c5_162x229mm",
            Kind::C6 => "iso_c6_114x162mm",
            Kind::B5 => "iso_b5_176x250mm",
        }
    }

    /// The long side and the short side.
    pub fn size(self) -> (f32, f32) {
        let (short, long) = points(self.media()).expect("the names above carry their size");
        (long, short)
    }
}

/// The short and long side of a paper's IPP media name.
pub fn paper_size(media: &str) -> Option<(f32, f32)> {
    points(media)
}

/// An envelope size a printer takes, under the name to ask it for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Offer {
    pub kind: Kind,
    pub media: String,
}

/// What a printer takes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Sizes {
    /// The one to start with is first.
    pub offers: Vec<Offer>,
    /// The printer lists no envelope; `offers` are those its custom size covers.
    pub custom: bool,
}

/// The first of each kind among `supported` (a printer's `media-supported`), and where it lists
/// none, the kinds that fit its custom size. `letter`: the region prints on Letter.
pub fn sizes(supported: &[String], letter: bool) -> Sizes {
    let same = |a: (f32, f32), b: (f32, f32)| (a.0 - b.0).abs() < 2.0 && (a.1 - b.1).abs() < 2.0;
    let listed = |kind: Kind| {
        let (long, short) = kind.size();
        let fits = |name: &&String| {
            !name.starts_with("custom_")
                && points(name).is_some_and(|s| same(s, (short, long)) || same(s, (long, short)))
        };
        let plain = |name: &&String| !name.to_lowercase().contains("borderless");
        let found = supported.iter().filter(fits);
        found
            .clone()
            .find(plain)
            .or_else(|| found.clone().next())
            .map(|media| Offer {
                kind,
                media: media.clone(),
            })
    };
    let mut offers: Vec<Offer> = Kind::ALL.into_iter().filter_map(listed).collect();
    let mut custom = false;
    if offers.is_empty() {
        let bound = |prefix: &str| {
            let name = supported.iter().find(|m| m.starts_with(prefix))?;
            points(name)
        };
        if let (Some(min), Some(max)) = (bound("custom_min_"), bound("custom_max_")) {
            custom = true;
            offers = Kind::ALL
                .into_iter()
                .filter(|kind| {
                    let (long, short) = kind.size();
                    short >= min.0 - 1.0
                        && short <= max.0 + 1.0
                        && long >= min.1 - 1.0
                        && long <= max.1 + 1.0
                })
                .map(|kind| {
                    let dimensions = kind.media().rsplit('_').next().unwrap_or_default();
                    Offer {
                        kind,
                        media: format!("custom_envelope_{dimensions}"),
                    }
                })
                .collect();
        }
    }
    let first: &[Kind] = if letter {
        &[Kind::Number10]
    } else {
        &[Kind::Dl, Kind::C5]
    };
    if let Some(at) = first
        .iter()
        .find_map(|k| offers.iter().position(|o| o.kind == *k))
    {
        let offer = offers.remove(at);
        offers.insert(0, offer);
    }
    Sizes { offers, custom }
}

/// Lines of text set in one size from a top left corner.
#[derive(Debug, Clone, PartialEq)]
pub struct Block {
    pub x: f32,
    pub y: f32,
    /// The type size.
    pub size: f32,
    /// From one line to the next.
    pub line: f32,
    pub lines: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Layout {
    pub width: f32,
    pub height: f32,
    pub from: Block,
    pub to: Block,
    /// An address does not fit even wrapped at the smallest size.
    pub too_long: bool,
}

/// The area mail sorting machines read: this far from the left and right edges,
const SIDE: f32 = 36.0;
/// the last line at least this far above the bottom edge, which keeps the bar code's corner free,
const BELOW: f32 = 45.0;
/// and the first line at most this far above it.
const HIGHEST: f32 = 198.0;
const FROM_X: f32 = 28.0;
const FROM_Y: f32 = 22.0;
const FROM_SIZE: f32 = 11.0;
const TO_SIZE: f32 = 16.0;
const SMALLEST: f32 = 8.0;
const LEADING: f32 = 1.35;

fn lines_of(text: &str) -> Vec<String> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(str::to_owned)
        .collect()
}

/// `line` cut at spaces, and inside a word that is too wide by itself, to lines `room` wide.
fn wrap(line: &str, room: f32, width: &dyn Fn(&str) -> f32) -> Vec<String> {
    let mut lines = Vec::new();
    let mut now = String::new();
    for word in line.split_whitespace() {
        let joined = if now.is_empty() {
            word.to_owned()
        } else {
            format!("{now} {word}")
        };
        if width(&joined) <= room {
            now = joined;
            continue;
        }
        if !now.is_empty() {
            lines.push(std::mem::take(&mut now));
        }
        for c in word.chars() {
            now.push(c);
            if now.chars().count() > 1 && width(&now) > room {
                now.pop();
                lines.push(std::mem::replace(&mut now, c.to_string()));
            }
        }
    }
    if !now.is_empty() {
        lines.push(now);
    }
    lines
}

/// The largest size from `preferred` down at which `text` goes into `room` (width, height),
/// wrapped only at the smallest. Gives the size, the lines, and whether they fit.
fn fit(
    text: &[String],
    preferred: f32,
    room: (f32, f32),
    measure: &dyn Fn(&str, f32) -> f32,
) -> (f32, Vec<String>, bool) {
    let tall = |size: f32, lines: usize| lines as f32 * size * LEADING <= room.1;
    let mut size = preferred;
    while size >= SMALLEST {
        if tall(size, text.len()) && text.iter().all(|l| measure(l, size) <= room.0) {
            return (size, text.to_vec(), true);
        }
        size -= 0.5;
    }
    let lines: Vec<String> = text
        .iter()
        .flat_map(|l| wrap(l, room.0, &|s| measure(s, SMALLEST)))
        .collect();
    let fits = tall(SMALLEST, lines.len());
    (SMALLEST, lines, fits)
}

/// Where the addresses go on an envelope `width` by `height`. `measure` gives the width of a
/// line set in a size. An empty `from` or `to` gives a block without lines.
pub fn layout(
    (width, height): (f32, f32),
    from: &str,
    to: &str,
    measure: &dyn Fn(&str, f32) -> f32,
) -> Layout {
    // A little right of the middle.
    let x = (width * 0.52).round();
    let highest = (height - HIGHEST).max(0.0);
    let lowest = height - BELOW;
    let room = (width - SIDE - x, lowest - highest);
    let (size, lines, to_fits) = fit(&lines_of(to), TO_SIZE, room, measure);
    let line = size * LEADING;
    let y = (height * 0.44)
        .round()
        .max(highest)
        .min(lowest - lines.len() as f32 * line)
        .max(highest);
    let to = Block {
        x,
        y,
        size,
        line,
        lines,
    };
    let room = (x - FROM_X, to.y - FROM_Y - 4.0);
    let (size, lines, from_fits) = fit(&lines_of(from), FROM_SIZE, room, measure);
    let from = Block {
        x: FROM_X,
        y: FROM_Y,
        size,
        line: size * LEADING,
        lines,
    };
    Layout {
        width,
        height,
        from,
        to,
        too_long: !(to_fits && from_fits),
    }
}

/// A quarter turn that lays an envelope on a page with its short side across.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Turn {
    /// The envelope's top edge runs down the page's right side, the stamp corner at the bottom.
    Right,
    /// The envelope's top edge runs up the page's left side, the stamp corner at the top.
    Left,
}

impl Turn {
    /// What the test sheet is printed with.
    pub const TEST: Turn = Turn::Right;

    /// The transform `[a b c d e f]` from the envelope `(width, height)` to the page, which is
    /// `height` wide and `width` long: `u = a·x + c·y + e`, `v = b·x + d·y + f`, both from the
    /// top left.
    pub fn matrix(self, (width, height): (f32, f32)) -> [f32; 6] {
        match self {
            Turn::Right => [0.0, 1.0, -1.0, 0.0, height, 0.0],
            Turn::Left => [0.0, -1.0, 1.0, 0.0, 0.0, width],
        }
    }
}

/// Which side of the test sheet was printed, as it lay in the printer: the side facing the
/// person, or the other.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Facing,
    Back,
}

/// The end of the test sheet the stamp corner came out at: the one that went in last, or the
/// one that went in first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum End {
    Top,
    Bottom,
}

/// What the test sheet showed about a printer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Feed {
    pub side: Side,
    pub stamp: End,
}

/// Where an envelope goes into a printer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Slot {
    /// Upright in the feed at the back: the person faces the sheet.
    Rear,
    /// Flat in a slot or bypass at the front: the person looks down on it.
    Front,
    /// Flat in a paper drawer.
    Tray,
}

impl Slot {
    /// What a printer's word for a paper source says, in IPP or PPD spelling. `None` for one
    /// that names no place, such as "main" or "auto".
    pub fn of(source: &str) -> Option<Slot> {
        let word = source.to_lowercase();
        let has = |any: &[&str]| any.iter().any(|w| word.contains(w));
        if has(&["manual", "by-pass", "bypass", "multi"]) || word.starts_with("mp") {
            Some(Slot::Front)
        } else if has(&["rear", "back"]) {
            Some(Slot::Rear)
        } else if has(&["tray", "cassette"]) {
            Some(Slot::Tray)
        } else {
            None
        }
    }

    /// The word of `sources` (a printer's) that stands for this slot.
    pub fn source(self, sources: &[String]) -> Option<&String> {
        let found = sources.iter().find(|s| Slot::of(s) == Some(self));
        // A printer with one drawer often calls it its main source.
        found.or_else(|| {
            sources
                .iter()
                .find(|s| self == Slot::Tray && s.eq_ignore_ascii_case("main"))
        })
    }
}

/// The paper source an envelope job asks for when nobody has chosen a slot: a manual or rear
/// feed if there is one, else the printer's own `default`, else a drawer if it has only drawers.
pub fn job_source(sources: &[String], default: Option<&str>) -> Option<String> {
    let feed = [Slot::Front, Slot::Rear]
        .into_iter()
        .find_map(|slot| slot.source(sources));
    let drawers = !sources.is_empty() && sources.iter().all(|s| Slot::of(s) == Some(Slot::Tray));
    feed.cloned()
        .or_else(|| default.filter(|d| Slot::of(d).is_some()).map(str::to_owned))
        .or_else(|| sources.first().filter(|_| drawers).cloned())
}

/// A corner of the envelope as the person sees it in the printer. Top is away from them when
/// it lies flat.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Corner {
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

/// How an envelope lies in the printer, stamp end first. The flap's fold is on the side of the
/// stamp corner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Lie {
    /// The front is the side seen. Where it is not, the stamp corner is underneath.
    pub front: bool,
    pub stamp: Corner,
}

/// How the envelope goes into `slot` of a printer that prints on `side`.
pub fn lie(slot: Slot, side: Side) -> Lie {
    let front = side == Side::Facing;
    let stamp = match (slot, front) {
        (Slot::Rear, true) => Corner::BottomRight,
        (Slot::Rear, false) => Corner::BottomLeft,
        (Slot::Front | Slot::Tray, true) => Corner::TopLeft,
        (Slot::Front | Slot::Tray, false) => Corner::TopRight,
    };
    Lie { front, stamp }
}

impl Feed {
    /// What to take for a printer that nothing is known about. Most print the upper side in a
    /// feed or slot and the lower one in a drawer, and start at the end that goes in first.
    pub fn usual(slot: Slot) -> Feed {
        Feed {
            side: match slot {
                Slot::Rear | Slot::Front => Side::Facing,
                Slot::Tray => Side::Back,
            },
            stamp: End::Top,
        }
    }

    /// What the printer does in truth when an envelope printed by `self` came out with the
    /// print on its `front` or else the flap side, and `upright` or upside down with the flap
    /// at the top.
    pub fn corrected(self, front: bool, upright: bool) -> Feed {
        let side = match (front, self.side) {
            (true, side) => side,
            (false, Side::Facing) => Side::Back,
            (false, Side::Back) => Side::Facing,
        };
        // On the flap side, upside down is what a stamp at the right end looks like.
        let stamp = match (front == upright, self.stamp) {
            (true, stamp) => stamp,
            (false, End::Top) => End::Bottom,
            (false, End::Bottom) => End::Top,
        };
        Feed { side, stamp }
    }

    /// How the page is turned so that the stamp end of the envelope goes in first. It then lies
    /// front facing the person with the stamp corner at the bottom right, or, for a printer that
    /// prints on the back, front away with the stamp corner behind the bottom left.
    pub fn turn(self) -> Turn {
        match self.stamp {
            End::Bottom => Turn::TEST,
            End::Top => Turn::Left,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every character half as wide as the type size.
    fn half(text: &str, size: f32) -> f32 {
        text.chars().count() as f32 * size / 2.0
    }

    #[test]
    fn the_addresses_stay_in_the_area_the_mail_machines_read() {
        let short = "Ann Lee\n4 Oak St\nAda, OH 45810";
        let long_line = "A".repeat(36);
        let many = "a\n".repeat(9);
        // (envelope, To, x, y, size, lines)
        let cases = [
            // #10: 52% across, 44% down.
            ((684.0, 297.0), short, 356.0, 131.0, 16.0, 3),
            // 36 characters in 684 - 36 - 356 = 292 points: 16 pt is the first that fits.
            ((684.0, 297.0), long_line.as_str(), 356.0, 131.0, 16.0, 1),
            // A2 is 414 wide: 414 - 36 - 215 = 163 points take 36 characters at 9 pt.
            ((414.0, 315.0), long_line.as_str(), 215.0, 139.0, 9.0, 1),
            // Between 297 - 198 = 99 and 297 - 45 = 252 nine lines take 12.5 pt (151.875
            // high), and then start at 100.125.
            ((684.0, 297.0), many.as_str(), 356.0, 100.125, 12.5, 9),
            // B5 is tall: the first line is no higher than 198 above the bottom.
            ((709.0, 499.0), short, 369.0, 301.0, 16.0, 3),
        ];
        for (envelope, to, x, y, size, lines) in cases {
            let got = layout(envelope, "", to, &half).to;
            assert_eq!((got.x, got.size, got.lines.len()), (x, size, lines), "{to}");
            assert!((got.y - y).abs() < 0.01, "{to}: {}", got.y);
            assert!(got.y + lines as f32 * got.line <= envelope.1 - 45.0 + 0.01);
            assert!(envelope.1 - got.y <= 198.0);
        }
        // Past 8 pt a line wraps: 163 points take 40 characters.
        let wrapped = layout((414.0, 315.0), "", &"word ".repeat(12), &half);
        assert_eq!((wrapped.to.size, wrapped.to.lines.len()), (8.0, 2));
        assert!(!wrapped.too_long);
        assert!(layout((414.0, 315.0), "", &"word\n".repeat(20), &half).too_long);
        let from = layout((684.0, 297.0), "Bo Ray\n\n  2 Elm Rd ", "", &half).from;
        assert_eq!((from.x, from.y, from.size), (28.0, 22.0, 11.0));
        assert_eq!(from.lines, ["Bo Ray", "2 Elm Rd"]);
    }

    #[test]
    fn each_of_the_four_test_sheets_gives_its_turn() {
        use End::{Bottom, Top};
        use Side::{Back, Facing};
        let envelope = (684.0, 297.0);
        // Where the envelope's stamp corner (its top right) lands on the 297 by 684 page: the
        // end that printed at the leading edge of the test sheet leads again.
        let cases = [
            (Facing, Bottom, (297.0, 684.0)),
            (Facing, Top, (0.0, 0.0)),
            (Back, Bottom, (297.0, 684.0)),
            (Back, Top, (0.0, 0.0)),
        ];
        for (side, stamp, corner) in cases {
            let [a, b, c, d, e, f] = Feed { side, stamp }.turn().matrix(envelope);
            let (x, y) = (684.0, 0.0);
            let landed = (a * x + c * y + e, b * x + d * y + f);
            assert_eq!(landed, corner, "{side:?} {stamp:?}");
        }
    }

    #[test]
    fn the_twelve_ways_an_envelope_goes_in_put_the_address_on_its_front() {
        use Corner::{BottomLeft, BottomRight, TopLeft, TopRight};
        use End::{Bottom, Top};
        use Side::{Back, Facing};
        use Slot::{Front, Rear, Tray};
        // (slot, side printed, stamp on the test sheet, front seen, stamp corner, turn)
        let cases = [
            (Rear, Facing, Bottom, true, BottomRight, Turn::Right),
            (Rear, Facing, Top, true, BottomRight, Turn::Left),
            (Rear, Back, Bottom, false, BottomLeft, Turn::Right),
            (Rear, Back, Top, false, BottomLeft, Turn::Left),
            (Front, Facing, Bottom, true, TopLeft, Turn::Right),
            (Front, Facing, Top, true, TopLeft, Turn::Left),
            (Front, Back, Bottom, false, TopRight, Turn::Right),
            (Front, Back, Top, false, TopRight, Turn::Left),
            (Tray, Facing, Bottom, true, TopLeft, Turn::Right),
            (Tray, Facing, Top, true, TopLeft, Turn::Left),
            (Tray, Back, Bottom, false, TopRight, Turn::Right),
            (Tray, Back, Top, false, TopRight, Turn::Left),
        ];
        for (slot, side, sheet, front, stamp, turn) in cases {
            let got = (lie(slot, side), Feed { side, stamp: sheet }.turn());
            assert_eq!(
                got,
                (Lie { front, stamp }, turn),
                "{slot:?} {side:?} {sheet:?}"
            );
        }
    }
}

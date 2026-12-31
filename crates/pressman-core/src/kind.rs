//! What sort of machine a printer is and what it is made of, as far as the server's attributes
//! and the printer's announcement tell.

use std::collections::BTreeSet;

/// The sorts that are told apart. [`Kind::Unknown`] is the answer whenever the hints are thin or
/// disagree.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Kind {
    Laser,
    Inkjet,
    Photo,
    /// Prints and scans.
    AllInOne,
    LargeFormat,
    /// Labels or receipts.
    Label,
    /// Writes a file.
    File,
    #[default]
    Unknown,
}

/// The attributes that say something about the sort. Any of them may be missing.
#[derive(Debug, Default)]
pub(crate) struct Hints<'a> {
    /// CUPS's `printer-type` bits.
    pub printer_type: u32,
    /// `printer-make-and-model`.
    pub model: &'a str,
    pub device_uri: &'a str,
    pub marker_types: &'a [String],
    /// `media-supported`.
    pub media: &'a [String],
    /// `marker-colors`, one for each of `marker_types`.
    pub marker_colors: &'a [String],
    /// `media-source-supported`, which CUPS also fills from a PPD's `InputSlot` choices.
    pub sources: &'a [String],
    /// `output-bin-supported`.
    pub bins: &'a [String],
}

/// What makes the marks on the paper.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Marks {
    Toner,
    Ink,
}

/// What a printer prints with, as one window on it shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Ink {
    Black,
    Cyan,
    Magenta,
    Yellow,
    /// Red, green and blue.
    Other(u8, u8, u8),
}

/// The parts of a printer that are known. A part nothing tells of is `false` or missing.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Machine {
    pub scanner: bool,
    pub feeder: bool,
    /// Paper goes in at the back.
    pub rear: bool,
    /// A paper drawer.
    pub drawer: bool,
    /// Pages come out on top, face down.
    pub top_out: bool,
    /// Black, cyan, magenta, yellow and then the others, each once.
    pub inks: Vec<Ink>,
    pub color: bool,
}

impl Machine {
    /// Adds what the printer's own announcement says. A fax machine has a feeder.
    pub fn announce(&mut self, scans: bool, fax: bool) {
        self.scanner |= scans || fax;
        self.feeder |= fax;
    }
}

/// The color of `#RRGGBB`.
fn ink(rgb: &str) -> Option<Ink> {
    let hex = rgb.strip_prefix('#').filter(|h| h.len() == 6)?;
    let byte = |at| u8::from_str_radix(hex.get(at..at + 2)?, 16).ok();
    let (r, g, b) = (byte(0)?, byte(2)?, byte(4)?);
    if r.max(g).max(b) < 0x40 {
        return Some(Ink::Black);
    }
    Some(match (r >= 0x80, g >= 0x80, b >= 0x80) {
        (false, true, true) => Ink::Cyan,
        (true, false, true) => Ink::Magenta,
        (true, true, false) => Ink::Yellow,
        _ => Ink::Other(r, g, b),
    })
}

/// What a printer of this `kind` is made of.
pub(crate) fn machine(hints: &Hints, kind: Kind) -> Machine {
    // One entry holds several colors where one cartridge does.
    let inks: BTreeSet<Ink> = hints
        .marker_colors
        .iter()
        .zip(hints.marker_types)
        .filter(|(_, t)| t.starts_with("ink") || t.starts_with("toner"))
        .flat_map(|(colors, _)| {
            colors
                .match_indices('#')
                .filter_map(move |(at, _)| colors.get(at..at + 7))
        })
        .filter_map(ink)
        .collect();
    let mut machine = Machine {
        scanner: kind == Kind::AllInOne || hints.printer_type & (SCANNER | MFP) != 0,
        rear: hints.sources.iter().any(|s| s == "rear"),
        drawer: hints.sources.iter().any(|s| s.starts_with("tray-")),
        top_out: hints.bins.iter().any(|b| b == "face-down"),
        inks: inks.into_iter().collect(),
        color: hints.printer_type & COLOR != 0,
        ..Machine::default()
    };
    machine.announce(false, hints.printer_type & FAX != 0);
    machine
}

// `printer-type` bits, from cups/cups.h.
pub(crate) const COLOR: u32 = 0x8;
const FAX: u32 = 0x4_0000;
pub(crate) const SCANNER: u32 = 0x200_0000;
const MFP: u32 = 0x400_0000;

/// The narrower side of a sheet or roll, in millimeters, from a size such as
/// `na_letter_8.5x11in`.
fn width(media: &str) -> Option<f32> {
    // The smallest custom size is a limit of the feeder, not paper anyone uses.
    if media.starts_with("custom_min_") {
        return None;
    }
    let size = media.rsplit('_').next()?;
    let (size, scale) = match size.strip_suffix("mm") {
        Some(size) => (size, 1.0),
        None => (size.strip_suffix("in")?, 25.4),
    };
    let (x, y) = size.split_once('x')?;
    Some(x.parse::<f32>().ok()?.min(y.parse().ok()?) * scale)
}

/// ISO A1 and ANSI D paper are wider than this; tabloid, A2 and banners are not.
const LARGE_FORMAT: f32 = 550.0;
/// Label and receipt stock, and photo paper up to 4 inches, is no wider than this.
const NARROW: f32 = 120.0;

/// The one of the two that is named, unless both or neither are.
fn either(toner: bool, ink: bool) -> Option<Marks> {
    match (toner, ink) {
        (true, false) => Some(Marks::Toner),
        (false, true) => Some(Marks::Ink),
        _ => None,
    }
}

pub(crate) fn classify(hints: &Hints) -> Kind {
    let model = hints.model.to_lowercase();
    let says = |words: &[&str]| words.iter().any(|w| model.contains(w));
    if hints.device_uri.starts_with("cups-pdf:") || says(&["cups-pdf"]) {
        return Kind::File;
    }
    if hints.printer_type & FAX != 0 {
        return Kind::Unknown;
    }
    let widths: Vec<f32> = hints.media.iter().filter_map(|m| width(m)).collect();
    if widths.iter().any(|&w| w >= LARGE_FORMAT) {
        return Kind::LargeFormat;
    }

    let color = hints.printer_type & COLOR != 0;
    let narrow = !widths.is_empty() && widths.iter().all(|&w| w <= NARROW);
    let labels = says(&["label", "receipt", "zebra", "zpl", " tm-t"]);
    let photo = says(&[
        "selphy",
        "picturemate",
        "stylus photo",
        "surelab",
        "photo printer",
    ]);
    if labels {
        // Sheets as wide as an office printer's say the name means something else.
        return if narrow || widths.is_empty() {
            Kind::Label
        } else {
            Kind::Unknown
        };
    }
    if narrow && !color {
        return Kind::Label;
    }

    if hints.printer_type & (SCANNER | MFP) != 0
        || says(&["mfp", "mfc-", "dcp-", "all-in-one", "multifunction"])
    {
        return Kind::AllInOne;
    }
    if photo {
        return Kind::Photo;
    }

    match marks(hints) {
        Some(Marks::Toner) => Kind::Laser,
        Some(Marks::Ink) => Kind::Inkjet,
        None => Kind::Unknown,
    }
}

/// What a printer puts on the paper, from its supplies and then from its model's name. An
/// all-in-one has one of the two as well.
pub(crate) fn marks(hints: &Hints) -> Option<Marks> {
    let supply = |word: &str| hints.marker_types.iter().any(|t| t.starts_with(word));
    let (toner, ink) = (supply("toner"), supply("ink"));
    if toner || ink {
        return either(toner, ink);
    }
    let model = hints.model.to_lowercase();
    let says = |words: &[&str]| words.iter().any(|w| model.contains(w));
    either(
        says(&["laser", "ecosys", "hl-l"]),
        says(&[
            "inkjet",
            "deskjet",
            "officejet",
            "pixma",
            "ecotank",
            "pagewide",
        ]),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_parts_a_server_tells_of() {
        let words = |list: &[&str]| list.iter().map(|w| w.to_string()).collect::<Vec<_>>();
        let parts =
            |printer_type, types: &[&str], colors: &[&str], sources: &[&str], bins: &[&str]| {
                let hints = Hints {
                    printer_type,
                    marker_types: &words(types),
                    marker_colors: &words(colors),
                    sources: &words(sources),
                    bins: &words(bins),
                    ..Hints::default()
                };
                machine(&hints, Kind::Unknown)
            };
        assert_eq!(parts(0, &[], &[], &[], &[]), Machine::default());
        // Color, scanner and multi-function bits; a waste box is no ink.
        assert_eq!(
            parts(
                0x8 | 0x200_0000,
                &["ink-cartridge", "waste-ink", "ink-cartridge"],
                &["#00FFFF#FF00FF#FFFF00", "#808080", "#000000"],
                &["rear", "main"],
                &["face-up"],
            ),
            Machine {
                scanner: true,
                rear: true,
                inks: vec![Ink::Black, Ink::Cyan, Ink::Magenta, Ink::Yellow],
                color: true,
                ..Machine::default()
            }
        );
        // A fax machine, with a drawer.
        assert_eq!(
            parts(
                0x4_0000,
                &["toner"],
                &["#000000"],
                &["tray-1", "manual"],
                &["face-down"]
            ),
            Machine {
                scanner: true,
                feeder: true,
                drawer: true,
                top_out: true,
                inks: vec![Ink::Black],
                ..Machine::default()
            }
        );
    }
}

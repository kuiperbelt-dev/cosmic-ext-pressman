//! What sort of machine a printer is, as far as the server's attributes tell.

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
}

// `printer-type` bits, from cups/cups.h.
const COLOR: u32 = 0x8;
const FAX: u32 = 0x4_0000;
const SCANNER: u32 = 0x200_0000;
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

/// The one of two sorts that is named, unless both or neither are.
fn either(laser: bool, inkjet: bool) -> Option<Kind> {
    match (laser, inkjet) {
        (true, false) => Some(Kind::Laser),
        (false, true) => Some(Kind::Inkjet),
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

    let supply = |word: &str| hints.marker_types.iter().any(|t| t.starts_with(word));
    let (toner, ink) = (supply("toner"), supply("ink"));
    if toner || ink {
        return either(toner, ink).unwrap_or_default();
    }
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
    .unwrap_or_default()
}

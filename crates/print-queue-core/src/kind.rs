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

#[cfg(test)]
mod tests {
    use super::*;

    const COLOR: u32 = 0x8;
    const BW: u32 = 0x4;
    const SMALL: u32 = 0x1000;
    const LARGE: u32 = 0x4000;
    const VARIABLE: u32 = 0x8000;
    const FAX: u32 = 0x40000;
    const SCANNER: u32 = 0x200_0000;
    const MFP: u32 = 0x400_0000;

    const OFFICE: &[&str] = &[
        "na_letter_8.5x11in",
        "iso_a4_210x297mm",
        "na_number-10_4.125x9.5in",
        "custom_min_3x5in",
        "custom_max_8.5x49in",
    ];
    const WIDE: &[&str] = &["iso_a4_210x297mm", "iso_a1_594x841mm"];
    const LABELS: &[&str] = &["oe_address_1.125x3.5in", "na_index-4x6_4x6in"];
    const ROLL: &[&str] = &["custom_min_25x25mm", "custom_max_104x1000mm"];

    fn words(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    fn kind(printer_type: u32, model: &str, markers: &[&str], media: &[&str]) -> Kind {
        classify(&Hints {
            printer_type,
            model,
            device_uri: "ipp://printer.invalid/ipp/print",
            marker_types: &words(markers),
            media: &words(media),
        })
    }

    #[test]
    fn nothing_known() {
        assert_eq!(classify(&Hints::default()), Kind::Unknown);
        assert_eq!(kind(0, "Local Raw Printer", &[], &[]), Kind::Unknown);
        assert_eq!(
            kind(BW | SMALL, "Generic PostScript Printer", &[], OFFICE),
            Kind::Unknown
        );
        assert_eq!(
            kind(COLOR | SMALL, "Remote Printer", &[], &["unknown"]),
            Kind::Unknown
        );
    }

    #[test]
    fn supplies_tell_laser_from_inkjet() {
        let toner = ["toner-cartridge", "waste-toner", "opc"];
        assert_eq!(kind(BW, "Acme 100", &toner[..1], OFFICE), Kind::Laser);
        assert_eq!(kind(BW, "Acme 100", &["toner"], &[]), Kind::Laser);
        assert_eq!(
            kind(COLOR, "Acme 100", &["ink-cartridge"], OFFICE),
            Kind::Inkjet
        );
        assert_eq!(
            kind(COLOR, "Acme 100", &["ink", "waste-ink"], &[]),
            Kind::Inkjet
        );
        // Parts that both sorts have say nothing.
        assert_eq!(
            kind(COLOR, "Acme 100", &["fuser", "other"], &[]),
            Kind::Unknown
        );
        // Both sorts of supply.
        assert_eq!(
            kind(COLOR, "Acme 100", &["toner", "ink"], &[]),
            Kind::Unknown
        );
    }

    #[test]
    fn the_model_name_where_supplies_are_not_reported() {
        for laser in [
            "HP LaserJet 4000",
            "Brother HL-L2350DW series",
            "Kyocera ECOSYS P2040dn",
            "Acme Color Laser 5",
        ] {
            assert_eq!(kind(BW, laser, &[], OFFICE), Kind::Laser, "{laser}");
        }
        for inkjet in [
            "HP DeskJet 2700 series - IPP Everywhere",
            "Canon PIXMA iP8700",
            "EPSON ET-2720 EcoTank",
            "Acme Inkjet 2",
        ] {
            assert_eq!(kind(COLOR, inkjet, &[], OFFICE), Kind::Inkjet, "{inkjet}");
        }
        assert_eq!(kind(COLOR, "Acme Laser Inkjet", &[], OFFICE), Kind::Unknown);
    }

    #[test]
    fn supplies_win_over_the_name() {
        assert_eq!(kind(BW, "Acme Inkjet 2", &["toner"], OFFICE), Kind::Laser);
        assert_eq!(kind(COLOR, "Acme LaserJet", &["ink"], OFFICE), Kind::Inkjet);
    }

    #[test]
    fn a_printer_that_scans() {
        assert_eq!(
            kind(COLOR | MFP, "Acme 300", &["ink"], OFFICE),
            Kind::AllInOne
        );
        assert_eq!(kind(BW | SCANNER, "Acme 300", &[], OFFICE), Kind::AllInOne);
        for model in [
            "HP LaserJet Pro MFP M428",
            "Brother MFC-J995DW",
            "Brother DCP-L2550DW",
            "Acme All-in-One 4",
        ] {
            assert_eq!(
                kind(BW, model, &["toner"], OFFICE),
                Kind::AllInOne,
                "{model}"
            );
        }
    }

    #[test]
    fn a_fax_queue_is_none_of_these() {
        assert_eq!(
            kind(BW | FAX | MFP, "HP LaserJet MFP Fax", &[], OFFICE),
            Kind::Unknown
        );
    }

    #[test]
    fn large_format_is_paper_at_least_22_inches_wide() {
        assert_eq!(
            kind(COLOR | LARGE, "Acme 900", &["ink"], WIDE),
            Kind::LargeFormat
        );
        assert_eq!(
            kind(COLOR, "Acme 900", &[], &["na_d_22x34in"]),
            Kind::LargeFormat
        );
        assert_eq!(
            kind(
                COLOR,
                "Acme 900",
                &[],
                &["custom_min_8x8in", "custom_max_44x1200in"]
            ),
            Kind::LargeFormat
        );
        assert_eq!(kind(COLOR | MFP, "Acme 900", &[], WIDE), Kind::LargeFormat);
        // A long banner or a tabloid sheet is not wide, though CUPS calls the banner large.
        assert_eq!(
            kind(
                BW | LARGE,
                "Acme 100",
                &[],
                &["na_letter_8.5x11in", "om_banner_215x1200mm"]
            ),
            Kind::Unknown
        );
        assert_eq!(
            kind(BW, "Acme 100", &[], &["na_ledger_11x17in"]),
            Kind::Unknown
        );
    }

    #[test]
    fn labels_and_receipts() {
        // Only narrow stock and no color.
        assert_eq!(kind(BW | SMALL, "Acme 50", &[], LABELS), Kind::Label);
        assert_eq!(kind(BW | VARIABLE, "Acme 50", &[], ROLL), Kind::Label);
        assert_eq!(kind(BW, "DYMO LabelWriter 450", &[], LABELS), Kind::Label);
        assert_eq!(kind(BW, "Zebra ZPL Label Printer", &[], &[]), Kind::Label);
        assert_eq!(kind(BW, "EPSON TM-T88V Receipt", &[], &[]), Kind::Label);
        assert_eq!(
            kind(COLOR, "Acme Color Label 60", &["ink"], LABELS),
            Kind::Label
        );
        // Color on narrow stock could be photos.
        assert_eq!(kind(COLOR, "Acme 50", &[], LABELS), Kind::Unknown);
        // The name says labels, the paper says sheets.
        assert_eq!(kind(BW, "Acme Label 5", &[], OFFICE), Kind::Unknown);
        // Custom sizes alone, as many office printers have them.
        assert_eq!(kind(BW | VARIABLE, "Acme 100", &[], OFFICE), Kind::Unknown);
    }

    #[test]
    fn photo_printers() {
        let postcard = &["na_index-4x6_4x6in"];
        assert_eq!(
            kind(COLOR, "Canon SELPHY CP1300", &[], postcard),
            Kind::Photo
        );
        assert_eq!(
            kind(COLOR, "EPSON PictureMate PM-400", &["ink"], postcard),
            Kind::Photo
        );
        assert_eq!(
            kind(COLOR, "Epson Stylus Photo R3000", &["ink"], OFFICE),
            Kind::Photo
        );
        // Photo in a series name is an ordinary inkjet.
        assert_eq!(
            kind(COLOR, "HP Photosmart 5520", &["ink"], OFFICE),
            Kind::Inkjet
        );
    }

    #[test]
    fn a_printer_that_writes_files() {
        let pdf = |model, device_uri| {
            classify(&Hints {
                printer_type: COLOR,
                model,
                device_uri,
                ..Hints::default()
            })
        };
        assert_eq!(pdf("Generic PDF", "cups-pdf:/"), Kind::File);
        assert_eq!(pdf("Generic CUPS-PDF Printer (no options)", ""), Kind::File);
        // A printer that reads PDF is not one that writes it.
        assert_eq!(
            pdf("Acme PDF", "ipp://printer.invalid/ipp/print"),
            Kind::Unknown
        );
    }
}

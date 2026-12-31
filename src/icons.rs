//! What stands for a printer. The small icon shows its sort when the server tells it, or what is
//! the matter; the picture, where there is room for it, shows what it is made of.

use cosmic::Element;
use cosmic::widget::icon::{self, Handle};
use cosmic_ext_parts::device_art::{self, Device};
use pressman_core::words::{PrinterStatus, Trouble};
use pressman_core::{Ink, Kind, Machine};

fn drawn(svg: &'static [u8]) -> Handle {
    let mut handle = icon::from_svg_bytes(svg);
    // The theme colors it.
    handle.symbolic = true;
    handle
}

macro_rules! icon {
    ($name:literal) => {
        drawn(include_bytes!(concat!(
            "../res/printers/",
            $name,
            "-symbolic.svg"
        )))
    };
}

fn of_kind(kind: Kind) -> Handle {
    match kind {
        Kind::Laser => icon!("laser"),
        Kind::Inkjet => icon!("inkjet"),
        Kind::Photo => icon!("photo"),
        Kind::AllInOne => icon!("all-in-one"),
        Kind::LargeFormat => icon!("large-format"),
        Kind::Label => icon!("label"),
        Kind::File => icon!("file"),
        Kind::Unknown => icon::from_name("printer-symbolic").size(16).handle(),
    }
}

fn device(kind: Kind, machine: &Machine) -> Option<Device> {
    Some(match kind {
        // A queue that writes a file is no machine.
        Kind::File => return None,
        Kind::Label => Device::LabelPrinter,
        Kind::Photo => Device::PhotoPrinter,
        Kind::LargeFormat => Device::LargeFormatPrinter,
        Kind::Laser | Kind::Inkjet | Kind::AllInOne | Kind::Unknown => {
            Device::Printer(device_art::Printer {
                scanner: machine.scanner,
                feeder: machine.feeder,
                rear: machine.rear,
                drawer: machine.drawer,
                top_out: machine.top_out,
                inks: machine.inks.iter().map(|&i| window(i)).collect(),
                color: machine.color,
            })
        }
    })
}

fn window(ink: Ink) -> device_art::Ink {
    match ink {
        Ink::Black => device_art::Ink::Black,
        Ink::Cyan => device_art::Ink::Cyan,
        Ink::Magenta => device_art::Ink::Magenta,
        Ink::Yellow => device_art::Ink::Yellow,
        Ink::Other(r, g, b) => device_art::Ink::Other(r, g, b),
    }
}

/// The picture of a printer `width` wide, or `None` where there is no machine to show.
pub fn picture<'a, M: 'a>(
    kind: Kind,
    machine: &Machine,
    width: f32,
    status: Option<PrinterStatus>,
) -> Option<Element<'a, M>> {
    let away = matches!(
        status,
        Some(PrinterStatus::NotConnected | PrinterStatus::Trouble(Trouble::Offline))
    );
    Some(device_art::picture(&device(kind, machine)?, width, away))
}

/// Trouble and a pause are told before the sort.
pub fn printer(status: PrinterStatus, kind: Kind) -> Handle {
    let name = match status {
        PrinterStatus::Trouble(_) | PrinterStatus::NotConnected => "dialog-warning-symbolic",
        PrinterStatus::Paused => "media-playback-pause-symbolic",
        _ => return of_kind(kind),
    };
    icon::from_name(name).size(16).handle()
}

/// The icon of the "Print envelope" window.
pub fn envelope() -> Handle {
    icon::from_svg_bytes(include_bytes!(
        "../res/dev.kuiperbelt.Pressman.Envelope.svg"
    ))
}

/// The app's own icon.
pub fn app() -> Handle {
    icon::from_svg_bytes(include_bytes!("../res/dev.kuiperbelt.Pressman.svg"))
}

/// A printer of no particular sort.
pub fn printer_sign() -> Handle {
    icon::from_name("printer-symbolic").size(16).handle()
}

pub fn warning() -> Handle {
    icon::from_name("dialog-warning-symbolic").size(16).handle()
}

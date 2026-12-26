//! The icon that stands for a printer: its sort when the server tells it, or what is the matter.

use cosmic::widget::icon::{self, Handle};
use print_queue_core::Kind;
use print_queue_core::words::PrinterStatus;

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

/// Trouble and a pause are told before the sort.
pub fn printer(status: PrinterStatus, kind: Kind) -> Handle {
    let name = match status {
        PrinterStatus::Trouble(_) => "dialog-warning-symbolic",
        PrinterStatus::Paused => "media-playback-pause-symbolic",
        _ => return of_kind(kind),
    };
    icon::from_name(name).size(16).handle()
}

//! Which form the window's content takes, and where the drawer goes.

use cosmic_ext_parts::drawer::{self, Place};

/// The width from which the list of printers keeps its names with a drawer beside it.
const NAMED: f32 = 700.0;
/// The width at which the list of jobs is still useful, its printers shown as icons.
const NEEDS: f32 = 560.0;

/// The list of printers: with names, with names where the width is short, and as icons alone.
pub const SIDEBAR: f32 = 248.0;
pub const SIDEBAR_NARROW: f32 = 232.0;
pub const SIDEBAR_ICONS: f32 = 56.0;
/// The width from which a row holds a job's title and, beside it, its state.
const TWO_COLUMNS: f32 = 520.0;

/// What the content needs: the printers keep their names where the window has room for that
/// and a drawer.
fn needs(window: f32, printers_listed: bool) -> f32 {
    match drawer::place(window, NAMED) {
        Place::Beside(_) if printers_listed => NAMED,
        _ => NEEDS,
    }
}

pub fn drawer_place(window: f32, printers_listed: bool) -> Place {
    drawer::place(window, needs(window, printers_listed))
}

/// The width the content has.
pub fn content_room(window: f32, printers_listed: bool, drawer_open: bool) -> f32 {
    drawer::content_room(window, needs(window, printers_listed), drawer_open)
}

/// How much the content gives up for lack of width.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Form {
    /// The sidebar and the status column give the titles some of theirs.
    pub narrow: bool,
    /// The Queue and Finished switch, which has no room in the header, sits over the list,
    /// and the list of printers is their icons alone.
    pub tight: bool,
    /// A job's state is under its title.
    pub stacked: bool,
    /// Buttons are their icons alone.
    pub compact: bool,
}

impl Form {
    pub fn at(width: f32) -> Self {
        let mut form = Self {
            narrow: width < 800.0,
            tight: width < 700.0,
            stacked: false,
            compact: width < 540.0,
        };
        form.stacked = width - form.sidebar() < TWO_COLUMNS;
        form
    }

    /// The width of the list of printers.
    pub fn sidebar(&self) -> f32 {
        match (self.tight, self.narrow) {
            (true, _) => SIDEBAR_ICONS,
            (_, true) => SIDEBAR_NARROW,
            _ => SIDEBAR,
        }
    }
}

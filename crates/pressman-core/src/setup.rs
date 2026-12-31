//! Setting printers up: adding, the defaults of one, removing, and what looks wrong.
//!
//! Where defaults are kept: what the printer should do is set on the server, where it holds
//! for every job and every program. A user the server refuses that gets it in
//! `~/.cups/lpoptions`, as does the choice of default printer, which is each user's own.
//! A queue cups-browsed makes is made anew after a restart, without what was set on the
//! server, so its defaults are kept in that file as well.

use std::fmt;

use ipp::model::DelimiterTag;
use ipp::value::IppValue;

use crate::address::{self, Device, Target};
use crate::client::{Client, Which, printer_uri};
use crate::discover::queue_identity;
use crate::error::Error;
use crate::found::{Found, clean, speaks_ipp, web};
use crate::identity::{Identity, group};
use crate::lookup::describe;
use crate::options::Options;
use crate::parse;
use crate::ppd::{self, BORDERLESS, Ppd};
use crate::printer::{Failure, listens};
use crate::region;
use crate::watch::Bus;
use crate::wire::{self, Request, code};

const ATTRIBUTES: &[&str] = &[
    "printer-name",
    "printer-info",
    "printer-make-and-model",
    "device-uri",
    "media-default",
    "media-supported",
    "sides-default",
    "sides-supported",
    "print-color-mode-default",
    "print-color-mode-supported",
    "cups-browsed",
    "cups-browsed-default",
    "print-quality-default",
    "MediaType-default",
    "InputSlot-default",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sides {
    One,
    /// Turned like a book.
    LongEdge,
    /// Turned like a notepad.
    ShortEdge,
}

impl Sides {
    fn keyword(self) -> &'static str {
        match self {
            Sides::One => "one-sided",
            Sides::LongEdge => "two-sided-long-edge",
            Sides::ShortEdge => "two-sided-short-edge",
        }
    }

    fn of(word: &str) -> Option<Sides> {
        [Sides::One, Sides::LongEdge, Sides::ShortEdge]
            .into_iter()
            .find(|s| s.keyword() == word)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColorMode {
    /// As the document is.
    Auto,
    Color,
    BlackAndWhite,
}

impl ColorMode {
    fn keyword(self) -> &'static str {
        match self {
            ColorMode::Auto => "auto",
            ColorMode::Color => "color",
            ColorMode::BlackAndWhite => "monochrome",
        }
    }

    fn of(word: &str) -> Option<ColorMode> {
        [ColorMode::Auto, ColorMode::Color, ColorMode::BlackAndWhite]
            .into_iter()
            .find(|c| c.keyword() == word)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Quality {
    Draft,
    Normal,
    High,
}

impl Quality {
    /// The IPP value, and the PPD's word.
    fn words(self) -> (i32, &'static str) {
        match self {
            Quality::Draft => (3, "Draft"),
            Quality::Normal => (4, "Normal"),
            Quality::High => (5, "High"),
        }
    }

    fn of(word: &str) -> Option<Quality> {
        [Quality::Draft, Quality::Normal, Quality::High]
            .into_iter()
            .find(|q| q.words().1.eq_ignore_ascii_case(word) || q.words().0.to_string() == word)
    }
}

/// A paper type or a tray: the PPD's word for it, and what the printer's maker calls it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Offered {
    pub id: String,
    pub text: Option<String>,
}

/// One printer's setup. The choices are only those the printer reports.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Setup {
    pub queue: String,
    pub name: String,
    pub model: Option<String>,
    pub is_default: bool,
    /// An IPP media name.
    pub paper: Option<String>,
    pub papers: Vec<String>,
    pub sides: Option<Sides>,
    pub sides_choices: Vec<Sides>,
    pub color: Option<ColorMode>,
    pub color_choices: Vec<ColorMode>,
    pub paper_type: Option<String>,
    pub paper_types: Vec<Offered>,
    pub quality: Option<Quality>,
    pub quality_choices: Vec<Quality>,
    /// Printing to the edge is on.
    pub borderless: bool,
    /// The papers that can be printed to the edge, of `papers`.
    pub borderless_papers: Vec<String>,
    pub tray: Option<String>,
    pub trays: Vec<Offered>,
    /// cups-browsed made the queue, and makes it again after it is removed.
    pub automatic: bool,
}

/// One change to a printer's setup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Choice {
    /// Needs an administrator.
    Name(String),
    Default,
    Paper(String),
    Sides(Sides),
    Color(ColorMode),
    PaperType(String),
    Quality(Quality),
    Borderless(bool),
    Tray(String),
}

/// The sheet that an ordinary job of this user comes out on.
#[derive(Debug, Clone, PartialEq)]
pub struct Sheet {
    /// An IPP media name, of the paper with its border.
    pub paper: String,
    /// What the printer leaves blank at the top, right, bottom and left, in points.
    pub margins: Option<[f32; 4]>,
    pub paper_type: Option<String>,
    pub tray: Option<String>,
}

/// Where a change was put.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stored {
    /// For everybody who prints through this server.
    Server,
    /// For this user alone.
    User,
}

/// Why no printer was added. Nothing is left behind, but for [`AddError::NotYet`].
#[derive(Debug)]
pub enum AddError {
    NeedsDriver,
    NoAnswer,
    NotAllowed,
    BadAddress,
    /// The server was still at work when the wait for it ran out: the printer may yet appear.
    NotYet,
    /// A document is printing on the queue that would become this printer's.
    Printing,
    Other(Error),
}

impl AddError {
    /// See [`Error::for_log`].
    pub fn for_log(&self) -> String {
        match self {
            AddError::Other(e) => e.for_log(),
            other => other.to_string(),
        }
    }
}

impl fmt::Display for AddError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AddError::NeedsDriver => f.write_str("the printer needs a driver"),
            AddError::NoAnswer => f.write_str("the printer did not answer"),
            AddError::NotAllowed => f.write_str("not allowed"),
            AddError::BadAddress => f.write_str("not a device address"),
            AddError::NotYet => f.write_str("the server has not finished adding it"),
            AddError::Printing => Error::Printing.fmt(f),
            AddError::Other(e) => e.fmt(f),
        }
    }
}

impl std::error::Error for AddError {}

/// Something that looks wrong about the printers set up.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Finding {
    /// Its paper is Letter where the region's is A4, or the other way, and it takes both.
    Paper {
        queue: String,
        paper: String,
        region: String,
    },
    /// The same device is set up again, as `others`.
    Twice { queue: String, others: Vec<String> },
    /// Its address is that of a USB device called `printer`, which the queue's model and names
    /// have nothing in common with.
    Another { queue: String, printer: String },
}

/// Words of a USB address that name no particular device.
const ANY_DEVICE: &[&str] = &["printer", "series", "usb", "unknown", "device"];
/// Drivers that serve printers of many names, so their model says nothing about the device.
const ANY_MODEL: &[&str] = &[
    "generic",
    "raw",
    "pcl",
    "postscript",
    "zpl",
    "epl",
    "esc/p",
    "unknown",
];

/// The words of a maker's or a model's name.
fn words(text: &str) -> Vec<String> {
    let text = text.to_lowercase();
    let text = text
        .replace("hewlett-packard", "hp")
        .replace("hewlett packard", "hp");
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_owned)
        .collect()
}

/// The device a `usb:` address names, when it is clearly not the printer the queue is for. A
/// queue with a driver for another maker's printer usually still has the device's own name, so
/// one word shared with the model or any of `names` is enough to say nothing.
fn another_device(address: &str, model: &str, names: &[&str]) -> Option<String> {
    let parts = address::split(address).filter(|p| p.scheme == "usb")?;
    let maker = address::decode(&parts.host);
    let product = address::decode(parts.path.trim_start_matches('/'));
    let lower = model.to_lowercase();
    if model.trim().is_empty() || ANY_MODEL.iter().any(|w| lower.contains(w)) {
        return None;
    }
    // A model has a number; without one the address is too vague to go by.
    if !product.chars().any(|c| c.is_ascii_digit()) {
        return None;
    }
    let mut theirs = words(&maker);
    theirs.extend(words(&product));
    theirs.retain(|w| !ANY_DEVICE.contains(&w.as_str()));
    let ours: Vec<String> = std::iter::once(model)
        .chain(names.iter().copied())
        .flat_map(words)
        .collect();
    // Written in one piece, so that "HL2350DW" is found in "HL-2350DW".
    let (all_theirs, all_ours) = (theirs.concat(), ours.concat());
    let within = |some: &[String], all: &str| {
        some.iter()
            .any(|w| w.len() >= 4 && all.contains(w.as_str()))
    };
    let shared = theirs.iter().any(|w| ours.contains(w))
        || within(&theirs, &all_ours)
        || within(&ours, &all_theirs);
    (!shared).then(|| clean(format!("{maker} {product}").trim()))
}

/// The name libcups gives the queue of an announced printer called `shown`: ASCII letters and
/// digits, `_` for each run of anything else, and no `_` at the end. A queue of that name is the
/// one CUPS would make by itself, so programs show one printer. A number is added when the name
/// is taken, where case does not count.
fn queue_name(shown: &str, taken: &[String]) -> String {
    let mut name = String::new();
    for c in clean(shown).chars() {
        if c.is_ascii_alphanumeric() {
            name.push(c);
        } else if !name.ends_with('_') {
            name.push('_');
        }
    }
    // CUPS takes 127 bytes; room is left for a number.
    name.truncate(120);
    if name.len() > 1 && name.ends_with('_') {
        name.pop();
    }
    if name.trim_matches('_').is_empty() {
        name = "printer".to_owned();
    }
    let free = |n: &str| !taken.iter().any(|t| t.eq_ignore_ascii_case(n));
    std::iter::once(name.clone())
        .chain((2..).map(|i| format!("{name}_{i}")))
        .find(|n| free(n))
        .expect("there is always a free number")
}

/// An IPP media name for what stands in `media-default` or `lpoptions`, which may use the PPD's
/// name.
fn media_name(value: &str, papers: &[String], ppd: &Ppd) -> String {
    if let Some(media) = ppd.media_of(value, papers) {
        return media.clone();
    }
    let start = match value {
        "Letter" => "na_letter_",
        "Legal" => "na_legal_",
        "A4" => "iso_a4_",
        "A5" => "iso_a5_",
        _ => return value.into(),
    };
    let found = papers.iter().find(|p| p.starts_with(start));
    found.map_or_else(|| value.into(), Clone::clone)
}

/// The model CUPS gives a queue without a driver, as one is until its adding is done.
const UNFINISHED: &str = "Local Raw Printer";
/// How long the server may take to add a printer, in seconds.
const ADDING_FOR: i32 = 600;

/// The words of `lpoptions` that set one thing, the one written first.
const PAPER_WORDS: &[&str] = &["media", "PageSize", "PageRegion", "media-col"];
const SIDES_WORDS: &[&str] = &["sides", "Duplex"];
const COLOR_WORDS: &[&str] = &["print-color-mode", "ColorModel"];
const TYPE_WORDS: &[&str] = &["MediaType", "media-type"];
const QUALITY_WORDS: &[&str] = &["print-quality", "cupsPrintQuality"];
const TRAY_WORDS: &[&str] = &["InputSlot", "media-source"];

impl Client {
    fn ppd(&self, queue: &str) -> Result<Option<Vec<u8>>, Error> {
        let mut request = Request::new(code::CUPS_GET_PPD)?;
        request.attribute("printer-uri", wire::uri(&printer_uri(queue))?)?;
        request.user(self.user())?;
        match self.send(request, "/") {
            Ok(answer) => answer.into_data().map(Some),
            // A queue without one.
            Err(Error::NotFound) => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// The setup of `queue` as the server has it, and its PPD.
    fn setup_of(&self, queue: &str) -> Result<(Setup, Ppd), Error> {
        let mut request = Request::new(code::GET_PRINTER_ATTRIBUTES)?;
        request.attribute("printer-uri", wire::uri(&printer_uri(queue))?)?;
        request.user(self.user())?;
        request.requested(ATTRIBUTES)?;
        let answer = self.send(request, "/")?;
        let group = answer
            .groups(DelimiterTag::PrinterAttributes)
            .next()
            .ok_or(Error::Protocol("no printer in the answer"))?;
        let text = |name| parse::string(group, name).filter(|v| !v.trim().is_empty());
        let words = |name| parse::strings(group, name);
        let ppd = Ppd::read(&self.ppd(queue)?.unwrap_or_default());
        let offered = |key| -> Vec<Offered> {
            let of = |c: &ppd::Entry| Offered {
                id: c.id.clone(),
                text: c.text.clone(),
            };
            ppd.choices(key).iter().map(of).collect()
        };
        let papers = words("media-supported");
        let set = |name, key| text(name).or_else(|| ppd.set_to(key).map(str::to_owned));
        let media = text("media-default");
        let borderless = media.as_deref().is_some_and(|m| m.ends_with(BORDERLESS))
            || ppd.set_to("PageSize").is_some_and(|size| {
                size.ends_with(BORDERLESS)
                    && media.as_deref() == ppd.media_of(size, &papers).map(String::as_str)
            });
        let quality = parse::integer(group, "print-quality-default")
            .map(|q| q.to_string())
            .or_else(|| ppd.set_to("cupsPrintQuality").map(str::to_owned));
        let quality_choices: Vec<Quality> = ppd
            .choices("cupsPrintQuality")
            .iter()
            .filter_map(|c| Quality::of(&c.id))
            .collect();
        let setup = Setup {
            queue: queue.into(),
            name: text("printer-info").unwrap_or_else(|| queue.into()),
            model: text("printer-make-and-model"),
            is_default: false,
            paper: media.as_deref().map(|m| media_name(m, &papers, &ppd)),
            borderless_papers: papers
                .iter()
                .filter(|p| ppd.borderless_of(p).is_some())
                .cloned()
                .collect(),
            papers: papers.clone(),
            paper_type: set("MediaType-default", "MediaType"),
            paper_types: offered("MediaType"),
            quality: quality
                .filter(|_| !quality_choices.is_empty())
                .and_then(|q| Quality::of(&q)),
            quality_choices,
            borderless,
            tray: set("InputSlot-default", "InputSlot"),
            trays: offered("InputSlot"),
            sides: text("sides-default").and_then(|s| Sides::of(&s)),
            sides_choices: words("sides-supported")
                .iter()
                .filter_map(|s| Sides::of(s))
                .collect(),
            color: text("print-color-mode-default").and_then(|c| ColorMode::of(&c)),
            color_choices: words("print-color-mode-supported")
                .iter()
                .filter_map(|c| ColorMode::of(c))
                .collect(),
            automatic: text("device-uri").is_some_and(|u| u.starts_with("implicitclass:"))
                || ["cups-browsed", "cups-browsed-default"].iter().any(|name| {
                    parse::boolean(group, name) == Some(true)
                        || text(name).is_some_and(|v| v == "true")
                }),
        };
        Ok((setup, ppd))
    }

    fn user_options(&self) -> Result<Options, Error> {
        match self.options_path() {
            Some(path) => Options::read(path).map_err(Error::Options),
            None => Ok(Options::default()),
        }
    }

    fn write_options(&self, options: &Options) -> Result<(), Error> {
        let path = self
            .options_path()
            .ok_or_else(|| Error::Options(std::io::Error::from(std::io::ErrorKind::NotFound)))?;
        options.write(path).map_err(Error::Options)
    }

    /// The default printer: the user's own choice, else the server's.
    pub fn default_printer(&self) -> Result<Option<String>, Error> {
        if let Some(name) = self.user_options()?.default_printer() {
            return Ok(Some(name.into()));
        }
        let mut request = Request::new(code::CUPS_GET_DEFAULT)?;
        request.user(self.user())?;
        request.requested(&["printer-name"])?;
        match self.send(request, "/") {
            Ok(answer) => Ok(answer
                .groups(DelimiterTag::PrinterAttributes)
                .find_map(|g| parse::string(g, "printer-name"))),
            Err(Error::NotFound) => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// The setup of `queue` as an ordinary job of this user gets it.
    pub fn setup(&self, queue: &str) -> Result<Setup, Error> {
        Ok(self.effective(queue)?.0)
    }

    /// The paper `queue` is set to, or the region's where it says none.
    pub fn sheet(&self, queue: &str) -> Result<Sheet, Error> {
        let (setup, ppd) = self.effective(queue)?;
        let paper = setup
            .paper
            .or_else(|| self.region_paper().map(str::to_owned))
            .unwrap_or_else(|| "na_letter_8.5x11in".into());
        let paper = paper.strip_suffix(BORDERLESS).unwrap_or(&paper).to_owned();
        Ok(Sheet {
            margins: ppd.margins(&paper),
            paper,
            paper_type: setup.paper_type,
            tray: setup.tray,
        })
    }

    /// [`Client::setup`] with the queue's PPD.
    fn effective(&self, queue: &str) -> Result<(Setup, Ppd), Error> {
        let (mut setup, ppd) = self.setup_of(queue)?;
        let options = self.user_options()?;
        let own = |words: &[&str]| words.iter().find_map(|w| options.get(queue, w));
        if let Some(paper) = own(PAPER_WORDS) {
            setup.borderless = paper.ends_with(BORDERLESS);
            setup.paper = Some(media_name(paper, &setup.papers, &ppd));
        }
        if let Some(paper_type) = own(TYPE_WORDS) {
            setup.paper_type = Some(paper_type.into());
        }
        if let Some(quality) = own(QUALITY_WORDS) {
            setup.quality = Quality::of(quality);
        }
        if let Some(tray) = own(TRAY_WORDS) {
            setup.tray = Some(tray.into());
        }
        if let Some(sides) = own(SIDES_WORDS) {
            setup.sides = match sides {
                "None" => Some(Sides::One),
                "DuplexNoTumble" => Some(Sides::LongEdge),
                "DuplexTumble" => Some(Sides::ShortEdge),
                other => Sides::of(other),
            };
        }
        if let Some(color) = own(COLOR_WORDS) {
            setup.color = match color {
                "Gray" => Some(ColorMode::BlackAndWhite),
                "RGB" | "CMYK" => Some(ColorMode::Color),
                other => ColorMode::of(other),
            };
        }
        setup.is_default = self
            .default_printer()?
            .is_some_and(|d| d.eq_ignore_ascii_case(queue));
        Ok((setup, ppd))
    }

    fn modify(&self, queue: &str, set: &[(&str, IppValue)]) -> Result<(), Error> {
        let request = self.modify_request(queue, set)?;
        self.send(request, "/admin/").map(drop)
    }

    fn modify_request(&self, queue: &str, set: &[(&str, IppValue)]) -> Result<Request, Error> {
        let mut request = Request::new(code::CUPS_ADD_MODIFY_PRINTER)?;
        request.attribute("printer-uri", wire::uri(&printer_uri(queue))?)?;
        request.user(self.user())?;
        for (name, value) in set {
            request.add(DelimiterTag::PrinterAttributes, name, value.clone())?;
        }
        Ok(request)
    }

    /// Writes the default into the queue's PPD, if it has one.
    fn set_in_ppd(&self, queue: &str, words: ppd::Words) -> Result<(), Error> {
        let Some(changed) = self
            .ppd(queue)?
            .and_then(|ppd| ppd::with_default(&ppd, words))
        else {
            return Ok(());
        };
        let mut request = Request::new(code::CUPS_ADD_MODIFY_PRINTER)?;
        request.attribute("printer-uri", wire::uri(&printer_uri(queue))?)?;
        request.user(self.user())?;
        self.send_with(request, "/admin/", &changed).map(drop)
    }

    /// Sets a default on the server, or in the user's options where the server refuses. With
    /// `keep` it is written to those options either way.
    fn set_default_value(
        &self,
        queue: &str,
        attribute: &str,
        (value, server): (&str, IppValue),
        in_ppd: Option<ppd::Words>,
        words: &[&str],
        keep: bool,
    ) -> Result<Stored, Error> {
        // Read first: a file that cannot be read stops the change before it is half made.
        let mut options = self.user_options()?;
        // CUPS starts the job on the printer over when it is given a PPD.
        if self.printing(queue)? {
            return Err(Error::Printing);
        }
        let own = format!("{}={value}", words[0]);
        let before = words.iter().any(|w| options.get(queue, w).is_some());
        let on_server = self
            .modify(queue, &[(attribute, server)])
            .and_then(|()| in_ppd.map_or(Ok(()), |words| self.set_in_ppd(queue, words)));
        match on_server {
            Ok(()) => {
                // The user's own older choice would win over what was just set.
                if keep {
                    options.change(queue, words, Some(&own));
                    self.write_options(&options)?;
                } else if before {
                    options.change(queue, words, None);
                    self.write_options(&options)?;
                }
                Ok(Stored::Server)
            }
            Err(Error::NotAllowed) => {
                options.change(queue, words, Some(&own));
                self.write_options(&options)?;
                Ok(Stored::User)
            }
            Err(e) => Err(e),
        }
    }

    /// Sets the paper, printed to the edge or not.
    fn set_paper(
        &self,
        setup: &Setup,
        ppd: &Ppd,
        paper: &str,
        borderless: bool,
    ) -> Result<Stored, Error> {
        let twin = ppd.borderless_of(paper).filter(|_| borderless);
        let value = twin.as_deref().unwrap_or(paper);
        let size = twin.as_deref().or_else(|| ppd.size_of(paper));
        self.set_default_value(
            &setup.queue,
            "media-default",
            (value, wire::keyword(value)?),
            size.map(ppd::page),
            PAPER_WORDS,
            setup.automatic,
        )
    }

    /// Changes one thing about `queue`. A value the printer does not report, or one its PPD
    /// says does not go with another setting, is [`Error::NotPossible`]. Anything but the name
    /// and the default printer is [`Error::Printing`] while a document is on the printer.
    pub fn choose(&self, queue: &str, choice: &Choice) -> Result<Stored, Error> {
        let (setup, ppd) = match choice {
            Choice::Name(_) | Choice::Default => (Setup::default(), Ppd::default()),
            _ => self.effective(queue)?,
        };
        let offered = |yes: bool| yes.then_some(()).ok_or(Error::NotPossible);
        let now = |key: &str| match key {
            "MediaType" => setup.paper_type.clone(),
            "InputSlot" => setup.tray.clone(),
            "cupsPrintQuality" => setup.quality.map(|q| q.words().1.to_owned()),
            "PageSize" => setup
                .paper
                .as_deref()
                .and_then(|p| ppd.size_of(p))
                .map(str::to_owned),
            "Duplex" => setup.sides.map(|s| ppd::sides(s).1),
            "ColorModel" => setup.color.and_then(ppd::color).map(|c| c.1),
            _ => ppd.set_to(key).map(str::to_owned),
        };
        let goes = |words: &ppd::Words| offered(!ppd.refuses(words.0[0], &words.1, now));
        let keyword = |attribute, value: &str, words: &[&str], in_ppd: Option<ppd::Words>| {
            if let Some(in_ppd) = &in_ppd {
                goes(in_ppd)?;
            }
            let server = (value, wire::keyword(value)?);
            self.set_default_value(queue, attribute, server, in_ppd, words, setup.automatic)
        };
        match choice {
            Choice::Name(name) => {
                // CUPS makes a queue of the name where there is none.
                self.setup_of(queue)?;
                let name = clean(name);
                offered(!name.is_empty())?;
                let value = name
                    .as_str()
                    .try_into()
                    .map(IppValue::TextWithoutLanguage)
                    .map_err(|_| Error::Protocol("name too long"))?;
                self.modify(queue, &[("printer-info", value)])?;
                Ok(Stored::Server)
            }
            Choice::Default => {
                let mut options = self.user_options()?;
                options.make_default(queue);
                self.write_options(&options)?;
                Ok(Stored::User)
            }
            Choice::Paper(paper) => {
                offered(setup.papers.contains(paper))?;
                if let Some(size) = ppd.size_of(paper) {
                    goes(&ppd::page(size))?;
                }
                self.set_paper(&setup, &ppd, paper, setup.borderless)
            }
            Choice::Borderless(on) => {
                let paper = setup.paper.as_ref().ok_or(Error::NotPossible)?;
                offered(!on || setup.borderless_papers.contains(paper))?;
                self.set_paper(&setup, &ppd, paper, *on)
            }
            Choice::Sides(sides) => {
                offered(setup.sides_choices.contains(sides))?;
                let in_ppd = Some(ppd::sides(*sides));
                keyword("sides-default", sides.keyword(), SIDES_WORDS, in_ppd)
            }
            Choice::Color(color) => {
                offered(setup.color_choices.contains(color))?;
                let (attribute, in_ppd) = ("print-color-mode-default", ppd::color(*color));
                keyword(attribute, color.keyword(), COLOR_WORDS, in_ppd)
            }
            Choice::PaperType(id) => {
                offered(setup.paper_types.iter().any(|t| t.id == *id))?;
                let in_ppd = Some(ppd::one(&["MediaType"], id));
                keyword("MediaType-default", id, TYPE_WORDS, in_ppd)
            }
            Choice::Tray(id) => {
                offered(setup.trays.iter().any(|t| t.id == *id))?;
                let in_ppd = Some(ppd::one(&["InputSlot"], id));
                keyword("InputSlot-default", id, TRAY_WORDS, in_ppd)
            }
            Choice::Quality(quality) => {
                offered(setup.quality_choices.contains(quality))?;
                let (number, word) = quality.words();
                let in_ppd = ppd::one(&["cupsPrintQuality"], word);
                goes(&in_ppd)?;
                self.set_default_value(
                    queue,
                    "print-quality-default",
                    (&number.to_string(), IppValue::Enum(number)),
                    Some(in_ppd),
                    QUALITY_WORDS,
                    setup.automatic,
                )
            }
        }
    }

    /// Why CUPS could not set up a queue at `address`.
    fn why_not(&self, bus: &Bus, address: &str) -> AddError {
        let Some(mut target) = target_of(bus, address) else {
            return AddError::NoAnswer;
        };
        let limit = std::time::Duration::from_secs(5);
        let asked = std::time::Instant::now();
        match describe(&mut target, limit) {
            Ok(_) | Err(Failure::SignIn) => AddError::NeedsDriver,
            // Still waking: what it would have said is not known.
            Err(_) if asked.elapsed() >= limit => AddError::NoAnswer,
            Err(_) if listens(&target, std::time::Duration::from_secs(3)) => AddError::NeedsDriver,
            Err(_) => AddError::NoAnswer,
        }
    }

    /// Adds the printer of `found` without a driver, under its `name`, and returns the queue's
    /// name. It starts with the region's paper where it takes that. It takes as long as the
    /// printer takes to say what it is, minutes for one that hardly answers.
    pub fn add(&self, bus: &Bus, found: &Found) -> Result<String, AddError> {
        let address = found.address.as_str();
        if !address::plain(address) || address.len() > 1023 || address.contains('@') {
            return Err(AddError::BadAddress);
        }
        if !speaks_ipp(address) {
            return Err(AddError::NeedsDriver);
        }
        let shown = match clean(&found.name) {
            name if name.is_empty() => "Printer".to_owned(),
            name => name,
        };
        // Adding under a name that is taken would change that printer. A queue CUPS made on
        // demand for this device is taken over: it has the name other programs know.
        let printers = self.printers().map_err(AddError::Other)?;
        let first = printers.iter().all(|p| p.temporary);
        let ours = queue_identity(address, &Bus::Off);
        let taken: Vec<String> = printers
            .into_iter()
            .filter(|p| {
                let same = || queue_identity(p.address.as_deref().unwrap_or(""), &Bus::Off);
                !(p.temporary && same().same(&ours))
            })
            .map(|p| p.name)
            .collect();
        // libcups names an announced printer by the name it announces.
        let announced = match address::device(address) {
            Some(Device::Service { name, .. }) => name,
            _ => shown.clone(),
        };
        let queue = queue_name(&announced, &taken);
        // A queue taken over starts its job over when it is changed.
        if self.printing(&queue).map_err(AddError::Other)? {
            return Err(AddError::Printing);
        }
        match self.create(&queue, &shown, address) {
            Ok(()) => {}
            // With no answer the server may still be at work on the queue, and CUPS 2.4
            // crashes when a queue is removed while it is being added.
            Err(Error::Unreachable(io)) => self.unanswered(&queue, io)?,
            Err(e) => {
                self.discard(&queue);
                return Err(match e {
                    Error::NotAllowed => AddError::NotAllowed,
                    _ => self.why_not(bus, address),
                });
            }
        }
        let setup = match self.setup_of(&queue) {
            Ok((setup, _)) => setup,
            // It is added; a server too busy to say more is left to it.
            Err(Error::Unreachable(_)) => return Ok(queue),
            Err(e) => {
                self.discard(&queue);
                return Err(AddError::Other(e));
            }
        };
        if setup.model.as_deref() == Some("Local Raw Printer") {
            self.discard(&queue);
            return Err(AddError::NeedsDriver);
        }
        if let Some(region) = self.region_paper()
            && setup.paper.as_deref() != Some(region)
            && setup.papers.iter().any(|p| p == region)
        {
            // The printer works with its own paper too, so a refusal here is no failure. A
            // server that stops answering gets nothing more to do.
            if let Err(Error::Unreachable(_)) = self.choose(&queue, &Choice::Paper(region.into())) {
                return Ok(queue);
            }
        }
        self.wait_for_it(&queue);
        // The only printer is the one to print on; failing at that leaves it added.
        if first && matches!(self.default_printer(), Ok(None)) {
            let _ = self.choose(&queue, &Choice::Default);
        }
        Ok(queue)
    }

    /// What became of a queue whose creation got no answer. CUPS can close the connection of a
    /// slow add and finish it all the same, so a queue that is complete counts as added.
    /// Nothing is removed.
    fn unanswered(&self, queue: &str, why: std::io::Error) -> Result<(), AddError> {
        use std::io::ErrorKind::{ConnectionRefused, NotFound, PermissionDenied};
        if matches!(why.kind(), NotFound | ConnectionRefused | PermissionDenied) {
            return Err(AddError::Other(Error::Unreachable(why)));
        }
        let model = self.setup_of(queue).ok().and_then(|(setup, _)| setup.model);
        match model {
            Some(model) if model != UNFINISHED => Ok(()),
            _ => Err(AddError::NotYet),
        }
    }

    /// Whether the server seems to be at work on `queue`: it is driverless, has no driver yet and
    /// changed lately. One left behind like that can be removed after [`ADDING_FOR`].
    fn is_being_added(&self, queue: &str) -> Result<bool, Error> {
        let mut request = Request::new(code::GET_PRINTER_ATTRIBUTES)?;
        request.attribute("printer-uri", wire::uri(&printer_uri(queue))?)?;
        request.user(self.user())?;
        request.requested(&[
            "device-uri",
            "printer-make-and-model",
            "printer-state-change-time",
            "printer-up-time",
        ])?;
        let answer = self.send(request, "/")?;
        let Some(group) = answer.groups(DelimiterTag::PrinterAttributes).next() else {
            return Ok(false);
        };
        let driverless = parse::string(group, "device-uri").is_some_and(|address| {
            ["ipp:", "ipps:", "dnssd:"]
                .iter()
                .any(|scheme| address.starts_with(scheme))
        });
        let unfinished =
            parse::string(group, "printer-make-and-model").is_some_and(|m| m == UNFINISHED);
        let time = |name| parse::integer(group, name);
        let lately = match (time("printer-up-time"), time("printer-state-change-time")) {
            (Some(now), Some(changed)) => now.saturating_sub(changed) < ADDING_FOR,
            _ => true,
        };
        Ok(driverless && unfinished && lately)
    }

    /// Has a job for a printer that does not answer tried again until it does, where the
    /// server's default is to stop the queue. A server without that policy refuses it.
    fn wait_for_it(&self, queue: &str) {
        if let Ok(policy) = wire::name_value("retry-current-job") {
            let _ = self.modify(queue, &[("printer-error-policy", policy)]);
        }
    }

    fn create(&self, queue: &str, shown: &str, address: &str) -> Result<(), Error> {
        let info = shown
            .try_into()
            .map(IppValue::TextWithoutLanguage)
            .map_err(|_| Error::Protocol("name too long"))?;
        let mut request = self.modify_request(
            queue,
            &[
                ("device-uri", wire::uri(address)?),
                ("ppd-name", wire::name_value("everywhere")?),
                ("printer-info", info),
                ("printer-is-accepting-jobs", IppValue::Boolean(true)),
                // A queue made on demand stays temporary unless told otherwise.
                ("printer-is-temporary", IppValue::Boolean(false)),
                // Idle, which is what `lpadmin -E` asks for.
                ("printer-state", IppValue::Enum(3)),
            ],
        )?;
        request.wait(self.add_limit());
        self.send(request, "/admin/").map(drop)
    }

    fn delete_queue(&self, queue: &str) -> Result<(), Error> {
        let mut request = Request::new(code::CUPS_DELETE_PRINTER)?;
        request.attribute("printer-uri", wire::uri(&printer_uri(queue))?)?;
        request.user(self.user())?;
        self.send(request, "/admin/").map(drop)
    }

    /// Removes what a failed add may have left.
    fn discard(&self, queue: &str) {
        let _ = self.delete_queue(queue);
    }

    /// How many jobs that removing `queue` now would throw away.
    pub fn waiting_jobs(&self, queue: &str) -> Result<usize, Error> {
        let jobs = self.jobs(Which::Queue)?;
        Ok(jobs.iter().filter(|j| j.printer == queue).count())
    }

    /// Removes the queue, its jobs, and the user's own choices about it.
    ///
    /// CUPS 2.4 crashes when a queue is removed while it is being added, by this program or by
    /// another, so such a queue is left alone.
    pub fn remove(&self, queue: &str) -> Result<(), Error> {
        if self.is_being_added(queue)? {
            return Err(Error::StillAdding);
        }
        self.delete_queue(queue)?;
        // The printer is gone; lines left about it do no harm, so this may fail quietly.
        if self.options_path().is_some_and(|p| p.exists())
            && let Ok(mut options) = self.user_options()
        {
            options.forget(queue);
            let _ = self.write_options(&options);
        }
        Ok(())
    }

    /// What looks wrong about the printers set up.
    pub fn findings(&self, bus: &Bus) -> Result<Vec<Finding>, Error> {
        // Nothing can be fixed about a queue that goes by itself.
        let printers = self.saved_printers()?;
        let mut found = Vec::new();
        if let Some(region) = self.region_paper() {
            for printer in &printers {
                // One removed meanwhile has nothing to say.
                let Ok(setup) = self.setup(&printer.name) else {
                    continue;
                };
                // Only Letter against A4: a photo or label paper is set on purpose.
                if let Some(paper) = setup.paper
                    && (paper == region::LETTER || paper == region::A4)
                    && paper != region
                    && setup.papers.iter().any(|p| p == region)
                {
                    found.push(Finding::Paper {
                        queue: setup.queue,
                        paper,
                        region: region.into(),
                    });
                }
            }
        }
        for printer in &printers {
            let Some(address) = printer.address.as_deref().filter(|a| a.starts_with("usb:")) else {
                continue;
            };
            let Ok(setup) = self.setup(&printer.name) else {
                continue;
            };
            let model = setup.model.as_deref().unwrap_or_default();
            if let Some(other) = another_device(address, model, &[&printer.name, &printer.title]) {
                found.push(Finding::Another {
                    queue: printer.name.clone(),
                    printer: other,
                });
            }
        }
        let identities: Vec<Identity> = printers
            .iter()
            .map(|p| queue_identity(p.address.as_deref().unwrap_or(""), bus))
            .collect();
        for members in group(&identities) {
            for &one in &members {
                let others: Vec<String> = members
                    .iter()
                    .filter(|&&other| other != one)
                    .map(|&other| printers[other].name.clone())
                    .collect();
                if !others.is_empty() {
                    found.push(Finding::Twice {
                        queue: printers[one].name.clone(),
                        others,
                    });
                }
            }
        }
        Ok(found)
    }

    /// The printer's own web page, `http` or `https`; `None` for one not on the network.
    pub fn web_page(&self, bus: &Bus, queue: &str) -> Result<Option<String>, Error> {
        let printers = self.printers()?;
        let printer = printers.into_iter().find(|p| p.name == queue);
        let Some(address) = printer.ok_or(Error::NotFound)?.address else {
            return Ok(None);
        };
        if let Some(mut target) = target_of(bus, &address) {
            let said = describe(&mut target, std::time::Duration::from_secs(5))
                .ok()
                .and_then(|about| about.more_info)
                .and_then(|url| web(&url));
            return Ok(said.or_else(|| home(&target.host)));
        }
        Ok(address::split(&address)
            .filter(|p| matches!(p.scheme.as_str(), "socket" | "lpd"))
            .and_then(|p| home(&address::decode(&p.host))))
    }
}

/// The page at the root of a host.
fn home(host: &str) -> Option<String> {
    let host = if host.contains(':') {
        format!("[{host}]")
    } else {
        host.to_owned()
    };
    web(&format!("http://{host}/"))
}

/// Where an IPP device address leads.
fn target_of(bus: &Bus, address: &str) -> Option<Target> {
    match address::device(address)? {
        Device::At(target) => Some(target),
        Device::Service { name, kind, domain } => address::resolve(bus, &name, &kind, &domain),
        Device::PerJob => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_queue_that_points_at_another_printer() {
        let cases = [
            // address, model, queue name, what is found
            (
                "usb:///M110S",
                "Brother QL-820NWB",
                "Brother_QL-820NWB",
                Some("M110S"),
            ),
            (
                "usb://Acme/Label%2060",
                "Zeta LQ-500",
                "Office",
                Some("Acme Label 60"),
            ),
            (
                "usb://Brother/HL-L2350DW%20series",
                "Brother HL-L2350DW, using brlaser",
                "laser",
                None,
            ),
            (
                "usb://HP/LaserJet%201020",
                "Hewlett-Packard LaserJet 1018",
                "office",
                None,
            ),
            (
                "usb://HP/ENVY%205000",
                "Hewlett-Packard Officejet",
                "office",
                None,
            ),
            // A compatible driver, on a queue named for the device.
            (
                "usb://Samsung/ML-1610",
                "HP LaserJet 4",
                "Samsung_ML-1610",
                None,
            ),
            ("usb://Acme/LQ500", "Zeta LQ-500, rev 2", "Office", None),
            ("usb://Acme/X100", "Generic PCL 6 Printer", "Office", None),
            ("usb://Unknown/Printer", "Brother QL-820NWB", "Office", None),
            ("socket://M110S", "Brother QL-820NWB", "Office", None),
        ];
        for (address, model, name, expected) in cases {
            let found = another_device(address, model, &[name]);
            assert_eq!(found.as_deref(), expected, "{address} {model}");
        }
    }
}

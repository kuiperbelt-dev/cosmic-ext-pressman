//! A queue's PPD: what it offers beyond the IPP attributes, and the defaults written in it. For
//! a queue that has one, CUPS's filters and print dialogs go by these.

use std::collections::BTreeMap;

use crate::setup::{ColorMode, Sides};

/// The end of the name of a size's twin that prints to the edge.
pub(crate) const BORDERLESS: &str = ".Borderless";

/// What a change means in PPD words: the keywords and the choice.
pub(crate) type Words = (&'static [&'static str], String);

const PAGE_KEYS: &[&str] = &["PageSize", "PageRegion", "ImageableArea", "PaperDimension"];

pub(crate) fn page(choice: &str) -> Words {
    (PAGE_KEYS, choice.into())
}

pub(crate) fn one(key: &'static [&'static str], choice: &str) -> Words {
    (key, choice.into())
}

pub(crate) fn sides(sides: Sides) -> Words {
    let choice = match sides {
        Sides::One => "None",
        Sides::LongEdge => "DuplexNoTumble",
        Sides::ShortEdge => "DuplexTumble",
    };
    one(&["Duplex"], choice)
}

pub(crate) fn color(color: ColorMode) -> Option<Words> {
    let choice = match color {
        ColorMode::Auto => return None,
        ColorMode::Color => "RGB",
        ColorMode::BlackAndWhite => "Gray",
    };
    Some(one(&["ColorModel"], choice))
}

/// `ppd` with `choice` as the default, or `None` when it does not offer that or has it already.
pub(crate) fn with_default(ppd: &[u8], (keys, choice): Words) -> Option<Vec<u8>> {
    let offered = format!("*{} {choice}", keys[0]);
    let lines: Vec<&[u8]> = ppd.split(|&b| b == b'\n').collect();
    // The choice's own line goes on with its translation or its code.
    if !lines.iter().any(|l| {
        l.strip_prefix(offered.as_bytes())
            .is_some_and(|rest| matches!(rest.first(), Some(b'/' | b':')))
    }) {
        return None;
    }
    let changed: Vec<Vec<u8>> = lines
        .iter()
        .map(|line| {
            let default = keys
                .iter()
                .find(|key| line.starts_with(format!("*Default{key}:").as_bytes()));
            match default {
                Some(key) => {
                    let end = if line.ends_with(b"\r") { "\r" } else { "" };
                    format!("*Default{key}: {choice}{end}").into_bytes()
                }
                None => line.to_vec(),
            }
        })
        .collect();
    let changed = changed.join(&b'\n');
    (changed != ppd).then_some(changed)
}

/// One choice of an option: the PPD's word and what the maker calls it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Entry {
    pub id: String,
    pub text: Option<String>,
}

#[derive(Debug, Default)]
struct Pick {
    default: Option<String>,
    choices: Vec<Entry>,
}

/// An option and a choice of it; without a choice, any but "off".
type Half = (String, Option<String>);

#[derive(Debug, Default)]
pub(crate) struct Ppd {
    options: BTreeMap<String, Pick>,
    /// Sizes in points.
    sizes: BTreeMap<String, (f32, f32)>,
    /// The printable part of each size: left, bottom, right and top, from the bottom left.
    areas: BTreeMap<String, [f32; 4]>,
    /// Pairs that do not go together.
    constraints: Vec<(Half, Half)>,
}

/// The options that are read.
const READ: &[&str] = &["PageSize", "MediaType", "cupsPrintQuality", "InputSlot"];

/// Text with `<hex>` runs decoded.
fn unescape(text: &str) -> String {
    let mut bytes = Vec::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('<') {
        let Some(end) = rest[at..].find('>') else {
            break;
        };
        let hex: String = rest[at + 1..at + end].split_whitespace().collect();
        let decoded: Option<Vec<u8>> = (hex.len().is_multiple_of(2) && !hex.is_empty())
            .then(|| {
                (0..hex.len())
                    .step_by(2)
                    .map(|i| {
                        hex.get(i..i + 2)
                            .and_then(|h| u8::from_str_radix(h, 16).ok())
                    })
                    .collect()
            })
            .flatten();
        bytes.extend_from_slice(&rest.as_bytes()[..at]);
        match decoded {
            Some(decoded) => bytes.extend(decoded),
            None => bytes.extend_from_slice(&rest.as_bytes()[at..=at + end]),
        }
        rest = &rest[at + end + 1..];
    }
    bytes.extend_from_slice(rest.as_bytes());
    String::from_utf8_lossy(&bytes).into_owned()
}

/// The points an IPP media name such as `iso_a4_210x297mm` stands for.
pub(crate) fn points(media: &str) -> Option<(f32, f32)> {
    let size = media.rsplit('_').next()?;
    let (size, per_unit) = match size.strip_suffix("in") {
        Some(size) => (size, 72.0),
        None => (size.strip_suffix("mm")?, 72.0 / 25.4),
    };
    let (width, height) = size.split_once('x')?;
    Some((
        width.parse::<f32>().ok()? * per_unit,
        height.parse::<f32>().ok()? * per_unit,
    ))
}

fn near(a: (f32, f32), b: (f32, f32)) -> bool {
    (a.0 - b.0).abs() < 2.0 && (a.1 - b.1).abs() < 2.0
}

impl Ppd {
    pub fn read(data: &[u8]) -> Ppd {
        let text = match std::str::from_utf8(data) {
            Ok(text) => text.to_owned(),
            // Latin-1, which older PPDs are written in.
            Err(_) => data.iter().map(|&b| char::from(b)).collect(),
        };
        let mut ppd = Ppd::default();
        for line in text.lines() {
            let line = line.trim_end();
            let Some(line) = line.strip_prefix('*') else {
                continue;
            };
            let Some((head, value)) = line.split_once(':') else {
                continue;
            };
            let value = value.trim().trim_matches('"');
            let (key, choice) = head.split_once(' ').unwrap_or((head, ""));
            if let Some(key) = key.strip_prefix("Default") {
                if READ.contains(&key) {
                    ppd.options.entry(key.into()).or_default().default = Some(value.into());
                }
            } else if READ.contains(&key) && !choice.is_empty() {
                let (id, text) = choice.split_once('/').unwrap_or((choice, ""));
                let text = unescape(text).trim().to_owned();
                ppd.options
                    .entry(key.into())
                    .or_default()
                    .choices
                    .push(Entry {
                        id: id.trim().into(),
                        text: (!text.is_empty()).then_some(text),
                    });
            } else if let Some((_, key)) = key.split_once('.')
                && READ.contains(&key)
                && let Some((id, text)) = choice.split_once('/')
                && let Some(pick) = ppd.options.get_mut(key)
                && let Some(entry) = pick.choices.iter_mut().find(|c| c.id == id)
            {
                // A translation, which is where the PPDs CUPS writes keep a choice's name.
                let text = unescape(text).trim().to_owned();
                entry.text = entry.text.take().or((!text.is_empty()).then_some(text));
            } else if key == "PaperDimension" && !choice.is_empty() {
                let id = choice.split_once('/').map_or(choice, |c| c.0);
                let mut both = value.split_whitespace().filter_map(|n| n.parse().ok());
                if let (Some(width), Some(height)) = (both.next(), both.next()) {
                    ppd.sizes.insert(id.trim().into(), (width, height));
                }
            } else if key == "ImageableArea" && !choice.is_empty() {
                let id = choice.split_once('/').map_or(choice, |c| c.0);
                let mut edges = value.split_whitespace().filter_map(|n| n.parse().ok());
                if let (Some(left), Some(bottom), Some(right), Some(top)) =
                    (edges.next(), edges.next(), edges.next(), edges.next())
                {
                    ppd.areas
                        .insert(id.trim().into(), [left, bottom, right, top]);
                }
            } else if key == "UIConstraints" {
                let mut halves: Vec<Half> = Vec::with_capacity(2);
                for word in value.split_whitespace() {
                    match (word.strip_prefix('*'), halves.last_mut()) {
                        (Some(option), _) => halves.push((option.into(), None)),
                        (None, Some(half)) => half.1 = Some(word.into()),
                        (None, None) => {}
                    }
                }
                if let [a, b] = halves.as_slice() {
                    ppd.constraints.push((a.clone(), b.clone()));
                }
            }
        }
        ppd
    }

    pub fn choices(&self, key: &str) -> &[Entry] {
        self.options.get(key).map_or(&[], |pick| &pick.choices)
    }

    pub fn set_to(&self, key: &str) -> Option<&str> {
        self.options.get(key)?.default.as_deref()
    }

    fn has(&self, key: &str, id: &str) -> bool {
        self.choices(key).iter().any(|c| c.id == id)
    }

    /// The page size for an IPP media name, without its border.
    pub fn size_of(&self, media: &str) -> Option<&str> {
        let wanted = points(media)?;
        self.choices("PageSize")
            .iter()
            .map(|c| c.id.as_str())
            .filter(|id| !id.ends_with(BORDERLESS))
            .find(|id| self.sizes.get(*id).is_some_and(|&s| near(s, wanted)))
    }

    /// The name of the twin of the size of `media` that prints without a border.
    pub fn borderless_of(&self, media: &str) -> Option<String> {
        let twin = format!("{}{BORDERLESS}", self.size_of(media)?);
        self.has("PageSize", &twin).then_some(twin)
    }

    /// What the printer leaves blank at the top, right, bottom and left of `media`, in
    /// points, printing with a border. `None` where the PPD does not say, or says nothing is.
    pub fn margins(&self, media: &str) -> Option<[f32; 4]> {
        let size = self.size_of(media)?;
        let (width, height) = *self.sizes.get(size)?;
        let [left, bottom, right, top] = *self.areas.get(size)?;
        let margins = [height - top, width - right, bottom, left].map(|m| m.max(0.0));
        margins.iter().any(|&m| m >= 0.5).then_some(margins)
    }

    /// The IPP media name among `papers` for a page size of this PPD.
    pub fn media_of<'a>(&self, size: &str, papers: &'a [String]) -> Option<&'a String> {
        let size = size.strip_suffix(BORDERLESS).unwrap_or(size);
        let wanted = *self.sizes.get(size)?;
        papers
            .iter()
            .find(|p| points(p).is_some_and(|s| near(s, wanted)))
    }

    /// Whether `choice` of `key` does not go with what `now` says the others are set to.
    pub fn refuses(&self, key: &str, choice: &str, now: impl Fn(&str) -> Option<String>) -> bool {
        let fits = |half: &Half, value: &str| match &half.1 {
            Some(wanted) => wanted == value,
            None => !matches!(value, "None" | "False" | "Off"),
        };
        self.constraints.iter().any(|(a, b)| {
            [(a, b), (b, a)].into_iter().any(|(this, other)| {
                this.0 == key
                    && fits(this, choice)
                    && now(&other.0).is_some_and(|v| fits(other, &v))
            })
        })
    }
}

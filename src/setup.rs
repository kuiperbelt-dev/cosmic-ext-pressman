//! What the window knows about setting printers up, apart from how it looks.

use std::collections::{BTreeMap, BTreeSet};

use pressman_core::{Found, LookupError, Offered, Printer, Quality, ServerSearch, Setup, region};

use crate::setup_worker::{Overview, Refusal, Search};
use crate::{fl, format};

/// One thing about a printer that has choices.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    Paper,
    PaperType,
    Quality,
    Tray,
    Sides,
    Color,
}

/// The queue to keep of those set up for one device: the default one, else one a person set up, else the first.
pub fn keeper<'a>(
    queues: &[&'a str],
    default: Option<&str>,
    automatic: &BTreeSet<String>,
) -> Option<&'a str> {
    queues
        .iter()
        .find(|q| Some(**q) == default)
        .or_else(|| queues.iter().find(|q| !automatic.contains(**q)))
        .or(queues.first())
        .copied()
}

/// The address being typed, and what answered at it.
#[derive(Debug, Default)]
pub struct Lookup {
    pub text: String,
    /// Counts the texts, so that an answer for an earlier one is dropped.
    number: u64,
    pub looking: bool,
    pub answer: Option<Result<Found, LookupError>>,
}

impl Lookup {
    /// The text has changed. Returns its number.
    pub fn typed(&mut self, text: String) -> u64 {
        if text != self.text {
            self.text = text;
            self.number += 1;
            self.looking = false;
            self.answer = None;
        }
        self.number
    }

    /// The address to ask about, when text `number` is still there and not yet asked about.
    pub fn begin(&mut self, number: u64) -> Option<(u64, String)> {
        let text = self.text.trim();
        if number != self.number || text.is_empty() || self.looking || self.answer.is_some() {
            return None;
        }
        self.looking = true;
        Some((number, text.to_owned()))
    }

    pub fn number(&self) -> u64 {
        self.number
    }

    pub fn answered(&mut self, number: u64, answer: Result<Found, LookupError>) {
        if number == self.number {
            self.looking = false;
            self.answer = Some(answer);
        }
    }
}

/// Puts what a search knows now into what is shown: entries keep their places, new ones go to the end. An entry that
/// the search has joined with another leaves.
pub fn merge(shown: &mut Vec<Found>, mut now: Vec<Found>) {
    let mut kept = Vec::with_capacity(now.len());
    for old in shown.iter() {
        let at = now
            .iter()
            .position(|n| n.id == old.id)
            .or_else(|| now.iter().position(|n| n.address == old.address));
        if let Some(at) = at {
            kept.push(now.remove(at));
        }
    }
    kept.append(&mut now);
    *shown = kept;
}

/// The page where printers are added.
#[derive(Debug)]
pub struct AddPage {
    /// The number of the search, and the way to stop it.
    pub number: u64,
    pub search: Option<Search>,
    pub found: Vec<Found>,
    pub finished: Option<ServerSearch>,
    /// Nothing has been found for a while.
    pub long: bool,
    /// The page for an address is shown.
    pub by_address: bool,
    pub lookup: Lookup,
    /// Shown because there is no printer, not because it was asked for.
    pub unasked: bool,
}

#[derive(Debug)]
pub struct NameEdit {
    pub queue: String,
    pub text: String,
    pub was: String,
}

/// The question before a printer is removed.
#[derive(Clone, Debug)]
pub struct Removal {
    pub queue: String,
    pub name: String,
    /// The printer that stays, when one of two is removed.
    pub keep: Option<(String, String)>,
    pub waiting: usize,
    pub automatic: bool,
}

/// The place where something was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    Name,
    Remove,
    Change,
}

/// What the overview was asked about: each printer's queue, name, address and paper.
pub type LookedOver = Vec<(String, String, Option<String>, Option<String>)>;

#[derive(Debug, Default)]
pub struct Setting {
    /// Of the printer on the Setup page.
    pub setup: Option<Setup>,
    /// The printer as it was when the setup was last asked for.
    pub asked_for: Option<Printer>,
    pub web: Option<(String, Option<String>)>,
    pub overview: Overview,
    /// What the overview was last asked for, and its number.
    pub looked_over: Option<LookedOver>,
    pub overviews: u64,
    pub refused: Option<(String, Refused, Refusal)>,
    /// The setting of the change that was refused.
    pub unchanged: Option<String>,
    /// The last change holds for this user alone.
    pub for_me: bool,
    pub choosing: Option<(Field, usize)>,
    pub name: Option<NameEdit>,
    pub removal: Option<Removal>,
    pub add: Option<AddPage>,
    /// Found entries being added: their ids and addresses.
    pub adding: BTreeMap<String, String>,
    pub failed: BTreeMap<String, Refusal>,
    /// A queue just added, shown once the server lists it.
    pub added: Option<String>,
    pub searches: u64,
    /// Counts the times the keyboard left the name field.
    pub lefts: u64,
}

/// The paper's common name, else its size.
pub fn paper_words(media: &str) -> String {
    format::paper(media)
}

/// The choices of paper as media name and words, the common ones first, one for each name. The paper set now stands
/// for its name.
pub fn papers(setup: &Setup) -> Vec<(String, String)> {
    let common = [region::LETTER, region::A4, "na_legal_", "iso_a5_"];
    let rank = |media: &str| {
        common
            .iter()
            .position(|c| media.starts_with(c))
            .unwrap_or(common.len())
    };
    let mut all: Vec<&String> = setup
        .papers
        .iter()
        .filter(|m| !m.starts_with("custom_"))
        .collect();
    all.sort_by_key(|m| (rank(m), Some(*m) != setup.paper.as_ref()));
    let mut shown: Vec<(String, String)> = Vec::with_capacity(all.len());
    for media in all {
        let words = paper_words(media);
        if !shown.iter().any(|(_, w)| *w == words) {
            shown.push((media.clone(), words));
        }
    }
    shown
}

/// The word for a paper type: ours for the common ones, else the maker's, else none.
fn type_word(offered: &Offered) -> Option<String> {
    Some(match offered.id.as_str() {
        "Stationery" | "Plain" => fl!("type-plain"),
        "StationeryHeavyweight" | "Cardstock" => fl!("type-thick"),
        "StationeryLightweight" => fl!("type-thin"),
        "StationeryRecycled" => fl!("type-recycled"),
        "Labels" => fl!("type-labels"),
        "Envelope" => fl!("type-envelope"),
        "PhotographicGlossy" | "PhotographicHighGloss" => fl!("type-glossy"),
        "PhotographicMatte" => fl!("type-matte"),
        "PhotographicSemiGloss" => fl!("type-semi-gloss"),
        "Photographic" => fl!("type-photo"),
        "StationeryCoated" => fl!("type-coated"),
        _ => return maker(offered),
    })
}

/// What the printer's maker calls it, when that says more than the PPD's own word.
fn maker(offered: &Offered) -> Option<String> {
    offered.text.clone().filter(|t| *t != offered.id)
}

fn tray_word(offered: &Offered) -> Option<String> {
    let number = offered
        .id
        .strip_prefix("Tray")
        .and_then(|n| n.parse::<u32>().ok());
    Some(match offered.id.as_str() {
        "Auto" => fl!("tray-auto"),
        "Manual" => fl!("tray-manual"),
        "Main" => fl!("tray-main"),
        "Rear" => fl!("tray-rear"),
        _ => match number {
            Some(number) => fl!("tray-number", number = number),
            None => return maker(offered),
        },
    })
}

/// The choices that have words, as id and words. Two with one word take the maker's words, and
/// where those do not part them, the one set now stands for both.
fn named(
    all: &[Offered],
    now: Option<&str>,
    word: fn(&Offered) -> Option<String>,
) -> Vec<(String, String)> {
    let words: Vec<Option<String>> = all.iter().map(word).collect();
    let mut shown: Vec<(String, String)> = Vec::with_capacity(all.len());
    for (offered, ours) in all.iter().zip(&words) {
        let Some(ours) = ours else {
            continue;
        };
        let twice = words.iter().filter(|w| w.as_ref() == Some(ours)).count() > 1;
        let words = maker(offered)
            .filter(|_| twice)
            .unwrap_or_else(|| ours.clone());
        match shown.iter_mut().find(|(_, w)| *w == words) {
            Some(same) if now == Some(offered.id.as_str()) => same.0 = offered.id.clone(),
            Some(_) => {}
            None => shown.push((offered.id.clone(), words)),
        }
    }
    shown
}

pub fn paper_types(setup: &Setup) -> Vec<(String, String)> {
    named(&setup.paper_types, setup.paper_type.as_deref(), type_word)
}

pub fn trays(setup: &Setup) -> Vec<(String, String)> {
    named(&setup.trays, setup.tray.as_deref(), tray_word)
}

/// Paper that photos are printed on.
pub fn is_photo_paper(id: &str) -> bool {
    id.starts_with("Photographic") || id == "Glossy"
}

pub fn quality_words(quality: Quality) -> String {
    match quality {
        Quality::Draft => fl!("quality-draft"),
        Quality::Normal => fl!("quality-normal"),
        Quality::High => fl!("quality-high"),
    }
}

pub fn sides_words(sides: pressman_core::Sides) -> String {
    use pressman_core::Sides;
    match sides {
        Sides::One => fl!("sides-one"),
        Sides::LongEdge => fl!("sides-both"),
        Sides::ShortEdge => fl!("sides-short"),
    }
}

pub fn color_words(color: pressman_core::ColorMode) -> String {
    use pressman_core::ColorMode;
    match color {
        ColorMode::Auto => fl!("color-auto"),
        ColorMode::Color => fl!("color-color"),
        ColorMode::BlackAndWhite => fl!("color-gray"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_printer_stays_then_one_set_up_by_a_person() {
        let automatic = BTreeSet::from(["made_by_itself".to_owned()]);
        let both = ["made_by_itself", "mine"];
        assert_eq!(
            keeper(&both, Some("made_by_itself"), &automatic),
            Some("made_by_itself")
        );
        assert_eq!(keeper(&both, None, &automatic), Some("mine"));
        assert_eq!(keeper(&both, Some("another"), &automatic), Some("mine"));
        assert_eq!(
            keeper(&["first", "second"], None, &BTreeSet::new()),
            Some("first")
        );
    }

    #[test]
    fn an_answer_for_an_earlier_address_is_dropped() {
        let mut lookup = Lookup::default();
        let first = lookup.typed("192.168.1.4".into());
        assert!(lookup.begin(first).is_some());
        let second = lookup.typed("192.168.1.40".into());
        let found = |name: &str| Found {
            name: name.into(),
            ..Found::default()
        };
        lookup.answered(first, Ok(found("the other one")));
        assert_eq!(lookup.answer, None);
        assert!(lookup.begin(first).is_none());
        assert!(lookup.begin(second).is_some());
        lookup.answered(second, Ok(found("this one")));
        lookup.answered(first, Err(LookupError::NoAnswer));
        assert_eq!(lookup.answer, Some(Ok(found("this one"))));
    }
}

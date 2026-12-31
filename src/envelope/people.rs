//! People from the address books, offered in To. The books are read while the envelope window is
//! open, through code that cannot change them (the `write` feature of `eds-contacts` is off).
//! Nothing that is read is logged or saved.

use std::collections::HashSet;

use contacts_core::{
    Address, Card, Contact, ContactId, Directory, Kind, NameSource, Row, Scope, fold,
};
use cosmic::iced::futures::{Stream, stream};
use eds_contacts::{Config, Event};

/// A change to the people known, with the cards already read.
#[derive(Clone, Debug)]
pub enum Change {
    Put(Vec<(ContactId, Card)>),
    Remove(Vec<ContactId>),
    BookGone(String),
    /// Whether the address book service answers.
    Service(bool),
}

/// What the address books hold, as it arrives. Ends with the stream. Without books, a service or
/// permission to read them there is never anything.
pub fn watch() -> impl Stream<Item = Change> {
    let books = eds_contacts::start(Config {
        log: std::sync::Arc::new(book_line),
        ..Config::default()
    });
    stream::unfold(books, |books| async move {
        loop {
            let changes = match books.events().recv().await.ok()? {
                Event::Cards(batch) => {
                    let id = |uid: &str| ContactId::new(&batch.book, uid);
                    if batch.removed.is_empty() {
                        let texts = batch.added.iter().chain(&batch.changed);
                        Change::Put(
                            texts
                                .filter_map(|text| {
                                    let uid = eds_contacts::card_uid(text)?;
                                    Some((id(&uid), Card::parse(text)))
                                })
                                .collect(),
                        )
                    } else {
                        Change::Remove(batch.removed.iter().map(|uid| id(uid)).collect())
                    }
                }
                Event::BookGone { uid } => Change::BookGone(uid),
                Event::Available => Change::Service(true),
                Event::Unavailable(_) => Change::Service(false),
                _ => continue,
            };
            return Some((changes, books));
        }
    })
}

/// Passes a line of the address book reader to the system log.
fn book_line(level: eds_contacts::Level, kind: &'static str, text: &str) {
    use cosmic_ext_log::Level;
    let level = match level {
        eds_contacts::Level::Error => Level::Error,
        eds_contacts::Level::Warning => Level::Warning,
        eds_contacts::Level::Info => Level::Info,
        eds_contacts::Level::Debug => Level::Debug,
    };
    cosmic_ext_log::line(level, kind, format_args!("{text}"));
}

pub fn apply(people: &mut Directory, change: Change) {
    match change {
        Change::Put(cards) => {
            for (id, card) in cards {
                people.put(id, card);
            }
        }
        Change::Remove(ids) => {
            for id in ids {
                people.remove(&id);
            }
        }
        Change::BookGone(book) => {
            people.remove_book(&book);
        }
        Change::Service(_) => {}
    }
}

/// A line of a list of addresses.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Suggestion {
    /// What To holds after picking it.
    pub address: String,
    /// The card's word for the address (`home`, `work`, or the person's own), when the person
    /// has several.
    pub label: Option<String>,
}

/// The most lines the list holds, recent addresses and people together.
const LINES: usize = 5;

/// The recent addresses for what is typed, then people from the books with a postal address.
/// Nobody is offered from the books with an address that already stands among the recent ones.
pub fn suggestions(
    recent: &[&str],
    people: &Directory,
    typed: &str,
    sender: Option<&str>,
) -> Vec<Suggestion> {
    let mut lines: Vec<Suggestion> = recent
        .iter()
        .take(LINES)
        .map(|&address| Suggestion {
            address: address.to_owned(),
            label: None,
        })
        .collect();
    let typed = typed.trim();
    if typed.contains('\n') {
        return lines;
    }
    let hits = people.search(typed, Scope::All);
    for found in found_among(hits.iter().map(|hit| hit.entry.contact()), sender) {
        if lines.len() >= LINES {
            break;
        }
        if !lines.iter().any(|line| {
            same(
                &line.address,
                &found.suggestion.address,
                found.name,
                found.at,
            )
        }) {
            lines.push(found.suggestion);
        }
    }
    lines
}

/// Everybody with a postal address, by name; those found for `typed` when there is something
/// typed. A person with several addresses stands once for each.
pub fn everyone(people: &Directory, typed: &str, sender: Option<&str>) -> Vec<Suggestion> {
    let typed = typed.trim();
    let contacts: Vec<&Contact> = if typed.is_empty() {
        people
            .rows(Scope::All)
            .into_iter()
            .filter_map(|row| match row {
                Row::Contact(entry) => Some(entry.contact()),
                Row::Heading(_) => None,
            })
            .collect()
    } else {
        let hits = people.search(typed, Scope::All);
        hits.iter().map(|hit| hit.entry.contact()).collect()
    };
    let mut seen = HashSet::new();
    found_among(contacts.into_iter(), sender)
        .map(|found| found.suggestion)
        .filter(|s| seen.insert(bare(&s.address)))
        .collect()
}

/// One postal address of one person.
struct Found<'a> {
    name: &'a str,
    at: &'a Address,
    suggestion: Suggestion,
}

/// The postal addresses of `contacts`, in their order.
fn found_among<'a>(
    contacts: impl Iterator<Item = &'a Contact>,
    sender: Option<&str>,
) -> impl Iterator<Item = Found<'a>> {
    contacts
        .filter(|c| !matches!(c.kind, Kind::MailingList | Kind::AppleGroup))
        .filter_map(|c| Some((name_of(c)?, c)))
        .flat_map(move |(name, contact)| {
            contact.addresses.iter().map(move |entry| {
                let label = (contact.addresses.len() > 1 && !entry.label.name.is_empty())
                    .then(|| entry.label.name.clone());
                Found {
                    name,
                    at: &entry.value,
                    suggestion: Suggestion {
                        address: written(name, &entry.value, sender),
                        label,
                    },
                }
            })
        })
}

/// The person's name, or the organization where there is no person.
fn name_of(contact: &Contact) -> Option<&str> {
    match contact.name_source {
        NameSource::Name | NameSource::Nickname | NameSource::Company => {
            Some(contact.display_name.as_str())
        }
        _ => Some(contact.organization.name.as_str()).filter(|name| !name.is_empty()),
    }
}

/// Letters and digits alone, without case or accents.
fn bare(text: &str) -> String {
    fold(text).chars().filter(|c| c.is_alphanumeric()).collect()
}

/// Whether `line` already stands for this person at this address: the same text, or the same
/// name with the same street and postal code, however the rest is written.
fn same(line: &str, address: &str, name: &str, at: &Address) -> bool {
    let whole = bare(line);
    let street = bare(&at.street);
    whole == bare(address)
        || (bare(line.lines().next().unwrap_or_default()) == bare(name)
            && !street.is_empty()
            && whole.contains(&street)
            && whole.contains(&bare(&at.postal_code)))
}

/// Where the town, the region and the postal code stand.
#[derive(Clone, Copy)]
enum Habit {
    /// "Town, Region 12345".
    Comma,
    /// "Town Region 12345".
    Space,
    /// Town, region and postal code each on a line.
    Below,
    /// "12345 Town"; with the region after it where `true`.
    Before(bool),
}

fn habit(country: Option<&str>) -> Habit {
    match country {
        Some("CA" | "AU" | "NZ") => Habit::Space,
        Some("GB" | "IE") => Habit::Below,
        Some("IT") => Habit::Before(true),
        Some(
            "AT" | "BE" | "CH" | "CZ" | "DE" | "DK" | "ES" | "FI" | "FR" | "LU" | "NL" | "NO"
            | "PL" | "PT" | "SE",
        ) => Habit::Before(false),
        _ => Habit::Comma,
    }
}

/// The names a card may give a country, beside its two letters.
const COUNTRIES: &[(&str, &[&str])] = &[
    ("AT", &["austria", "osterreich"]),
    ("AU", &["australia"]),
    ("BE", &["belgium", "belgie", "belgique"]),
    ("BR", &["brazil", "brasil"]),
    ("CA", &["canada"]),
    ("CH", &["switzerland", "schweiz", "suisse", "svizzera"]),
    ("CZ", &["czechia", "czech republic", "cesko"]),
    ("DE", &["germany", "deutschland"]),
    ("DK", &["denmark", "danmark"]),
    ("ES", &["spain", "espana"]),
    ("FI", &["finland", "suomi"]),
    ("FR", &["france"]),
    (
        "GB",
        &[
            "uk",
            "united kingdom",
            "great britain",
            "england",
            "scotland",
            "wales",
            "northern ireland",
        ],
    ),
    ("IE", &["ireland", "eire"]),
    ("IN", &["india"]),
    ("IT", &["italy", "italia"]),
    ("JP", &["japan"]),
    ("LU", &["luxembourg"]),
    ("MX", &["mexico"]),
    ("NL", &["netherlands", "the netherlands", "nederland"]),
    ("NO", &["norway", "norge"]),
    ("NZ", &["new zealand"]),
    ("PL", &["poland", "polska"]),
    ("PT", &["portugal"]),
    ("SE", &["sweden", "sverige"]),
    (
        "US",
        &[
            "usa",
            "united states",
            "united states of america",
            "america",
        ],
    ),
    ("ZA", &["south africa"]),
];

fn code(country: &str) -> Option<&'static str> {
    let country = fold(country).replace('.', "");
    let country = country.trim();
    COUNTRIES
        .iter()
        .find(|(code, names)| code.eq_ignore_ascii_case(country) || names.contains(&country))
        .map(|&(code, _)| code)
}

/// The two letters of the sender's country, from the locale that says how addresses are written.
pub fn sender() -> Option<String> {
    let locale = ["LC_ALL", "LC_ADDRESS", "LANG"]
        .iter()
        .find_map(|name| std::env::var(name).ok().filter(|v| !v.is_empty()))?;
    let (_, rest) = locale.split_once('_')?;
    let country: String = rest.chars().take_while(char::is_ascii_alphabetic).collect();
    (country.len() == 2).then(|| country.to_ascii_uppercase())
}

/// An envelope's lines: the name, the street, then town and postal code in the order of the
/// country the letter goes to, and that country in capitals when it is not the sender's.
fn written(name: &str, at: &Address, sender: Option<&str>) -> String {
    let country = at.country.trim();
    let to = if country.is_empty() {
        sender
    } else {
        code(country).or(sender)
    };
    let abroad = !country.is_empty() && code(country).is_none_or(|c| Some(c) != sender);
    let join = |parts: &[&str], with: &str| {
        let parts: Vec<&str> = parts.iter().copied().filter(|p| !p.is_empty()).collect();
        parts.join(with)
    };
    let (town, region, postal) = (&*at.locality, &*at.region, &*at.postal_code);
    let mut lines: Vec<String> = [name, &at.street, &at.extended, &at.po_box]
        .iter()
        .flat_map(|part| part.lines())
        .map(str::to_owned)
        .collect();
    match habit(to) {
        Habit::Comma => lines.push(join(&[town, &join(&[region, postal], " ")], ", ")),
        Habit::Space => lines.push(join(&[town, region, postal], " ")),
        Habit::Below => lines.extend([town, region, postal].map(str::to_owned)),
        Habit::Before(with_region) => {
            let region = if with_region { region } else { "" };
            lines.push(join(&[postal, town, region], " "));
        }
    }
    if abroad {
        lines.push(country.to_uppercase());
    }
    lines.retain(|line| !line.trim().is_empty());
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_is_written_as_the_country_it_goes_to_writes_it() {
        // (sender, ADR as a card holds it, the lines under the name)
        let table = [
            (
                "US",
                ";Apt 2;12 Alder Way;Fernvale;OR;97000;USA",
                "12 Alder Way\nApt 2\nFernvale, OR 97000",
            ),
            (
                "US",
                ";;Birkenweg 3;Lindental;Bayern;80000;Germany",
                "Birkenweg 3\n80000 Lindental\nGERMANY",
            ),
            (
                "DE",
                ";;Birkenweg 3;Lindental;;80000;",
                "Birkenweg 3\n80000 Lindental",
            ),
            (
                "DE",
                ";;12 Alder Way;Fernvale;OR;97000;United States",
                "12 Alder Way\nFernvale, OR 97000\nUNITED STATES",
            ),
            (
                "GB",
                ";;4 Mill Lane;Ambleford;;AB1 2CD;UK",
                "4 Mill Lane\nAmbleford\nAB1 2CD",
            ),
            (
                "US",
                ";;8 Harbour St;Port Ellery;NS;B0J 1A0;Canada",
                "8 Harbour St\nPort Ellery NS B0J 1A0\nCANADA",
            ),
        ];
        for (sender, adr, expected) in table {
            let card = Card::parse(&format!(
                "BEGIN:VCARD\r\nVERSION:3.0\r\nFN:Robin Vale\r\nADR:{adr}\r\nEND:VCARD\r\n"
            ));
            let at = &card.contact().addresses[0].value;
            assert_eq!(
                written("Robin Vale", at, Some(sender)),
                format!("Robin Vale\n{expected}"),
                "from {sender}: {adr}"
            );
        }
    }
}

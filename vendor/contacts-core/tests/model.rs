mod common;
use common::card;
use contacts_core::*;

fn lab(name: &str) -> Label {
    Label {
        name: name.into(),
        custom: false,
    }
}
fn custom(name: &str) -> Label {
    Label {
        name: name.into(),
        custom: true,
    }
}
fn pairs<T: Clone>(v: &[Labeled<T>]) -> Vec<(T, Label, bool)> {
    v.iter()
        .map(|l| (l.value.clone(), l.label.clone(), l.preferred))
        .collect()
}
fn s(x: &str) -> String {
    x.to_string()
}
fn date(y: Option<u16>, m: u8, d: u8) -> PartialDate {
    PartialDate {
        year: y,
        month: m,
        day: d,
    }
}

#[test]
fn google_card() {
    let k = card("01");
    let c = k.contact();
    assert_eq!(c.kind, Kind::Person);
    assert_eq!(c.display_name, "Dr. Jamie Q. Sample Jr.");
    assert_eq!(
        c.name,
        NameParts {
            prefix: s("Dr."),
            given: s("Jamie"),
            additional: s("Q."),
            family: s("Sample"),
            suffix: s("Jr.")
        }
    );
    assert_eq!(c.nicknames, ["Jay"]);
    assert_eq!(
        c.organization,
        Organization {
            name: s("Example Co"),
            units: vec![s("Research")]
        }
    );
    assert_eq!(c.title, "Engineer");
    assert_eq!(
        pairs(&c.phones),
        [
            (s("+1 555-0100"), lab("mobile"), false),
            (s("+1 555-0101"), custom("Cabin"), false)
        ]
    );
    assert_eq!(
        pairs(&c.emails),
        [
            (s("jamie@example.com"), lab("home"), false),
            (s("jamie.sample@work.example.com"), lab("work"), false),
            (s("boat@example.com"), custom("Boat club"), false),
        ]
    );
    assert_eq!(c.addresses.len(), 1);
    assert_eq!(c.addresses[0].value.street, "1 Main St\nApt 2");
    assert_eq!(
        c.addresses[0].value.one_line(),
        "1 Main St, Apt 2, Sampleton, ST, 00000, USA"
    );
    assert_eq!(
        pairs(&c.urls),
        [(s("https://example.com/jamie"), custom("PROFILE"), false)]
    );
    assert_eq!(c.birthday, Some(date(Some(1980), 4, 2)));
    assert_eq!(
        pairs(&c.dates),
        [(date(Some(2015), 6, 7), lab("anniversary"), false)]
    );
    assert_eq!(
        pairs(&c.related),
        [(
            Related {
                name: s("Robin Sample"),
                reference: None
            },
            lab("spouse"),
            false
        )]
    );
    assert_eq!(c.notes, "Met at the fair, 2019\nLikes tea; not coffee");
    assert_eq!(c.categories, ["myContacts", "starred", "Book club"]);
    assert_eq!(
        c.photo,
        Some(Photo::Location(s(
            "https://photos.example.com/contacts/jamie123"
        )))
    );
    assert!(k.photo_bytes().is_none());
}

#[test]
fn apple_card() {
    let k = card("02");
    let c = k.contact();
    assert_eq!(c.uid, "ann-apple-2");
    assert_eq!(c.display_name, "Ann Placeholder");
    assert_eq!(
        pairs(&c.phones),
        [
            (s("555-0110"), lab("mobile"), true),
            (s("555-0111"), lab("home fax"), false)
        ]
    );
    assert_eq!(
        pairs(&c.emails),
        [
            (s("ann@example.com"), lab("home"), true),
            (s("ann.club@example.com"), custom("Chess, Fridays"), false)
        ]
    );
    assert_eq!(Contact::primary(&c.phones).unwrap().value, "555-0110");
    assert_eq!(c.birthday, Some(date(None, 4, 2)));
    assert_eq!(
        pairs(&c.dates),
        [(date(Some(2015), 6, 7), lab("anniversary"), true)]
    );
    assert_eq!(
        pairs(&c.related),
        [(
            Related {
                name: s("Pat Placeholder"),
                reference: None
            },
            lab("mother"),
            true
        )]
    );
    assert_eq!(
        pairs(&c.messaging),
        [(
            Im {
                service: s("jabber"),
                address: s("ann@chat.example.com")
            },
            lab("home"),
            true
        )]
    );
    assert_eq!(
        c.social,
        [Social {
            service: s("mastodon"),
            user: s("ann"),
            url: s("https://social.example.com/@ann")
        }]
    );
    assert_eq!(c.revision, "2026-12-01T10:00:00Z");
}

#[test]
fn nextcloud_30_card() {
    let c = card("04").contact().clone();
    assert_eq!(c.uid, "0f6b2a9c-0000-4000-8000-000000000004");
    assert_eq!(pairs(&c.phones), [(s("555 0130"), lab("home"), false)]);
    let a = &c.addresses[0].value;
    assert_eq!(
        (a.po_box.as_str(), a.extended.as_str(), a.street.as_str()),
        ("PO Box 9", "Back house", "4 Elm Rd")
    );
    assert_eq!(
        (
            a.locality.as_str(),
            a.region.as_str(),
            a.postal_code.as_str(),
            a.country.as_str()
        ),
        ("Townsville", "", "0000", "Norway")
    );
    assert_eq!(c.categories, ["Family", "Food, wine", "Work"]);
    assert_eq!(
        pairs(&c.related),
        [(
            Related {
                name: s("Ann Placeholder"),
                reference: None
            },
            custom("friend"),
            false
        )]
    );
    assert_eq!(c.social[0].service, "mastodon");
    assert_eq!(c.social[0].user, "");
}

#[test]
fn nextcloud_40_card() {
    let c = card("05").contact().clone();
    assert_eq!(c.uid, "urn:uuid:0f6b2a9c-0000-4000-8000-000000000005");
    assert_eq!(c.display_name, "Sam Fixture");
    assert_eq!(c.name.additional, "A.,B.");
    assert_eq!(
        pairs(&c.phones),
        [
            (s("+1-555-0140"), lab("mobile"), true),
            (s("555 0141"), lab("work"), false)
        ]
    );
    assert_eq!(c.birthday, Some(date(None, 4, 2)));
    assert_eq!(
        pairs(&c.dates),
        [(date(Some(2015), 6, 7), lab("anniversary"), false)]
    );
    assert_eq!(c.addresses[0].value.street, "5 Pine St");
    assert_eq!(
        pairs(&c.related),
        [(
            Related {
                name: s(""),
                reference: Some(s("urn:uuid:0f6b2a9c-0000-4000-8000-000000000004"))
            },
            custom("friend"),
            false
        )]
    );
    assert_eq!(
        pairs(&c.messaging),
        [(
            Im {
                service: s("xmpp"),
                address: s("sam@chat.example.com")
            },
            lab("home"),
            false
        )]
    );
}

#[test]
fn outlook_21_card() {
    let c = card("06").contact().clone();
    assert_eq!(c.display_name, "Dana Mockup");
    assert_eq!(c.organization.units, ["Sales"]);
    assert_eq!(c.title, "Account Manager");
    assert_eq!(
        pairs(&c.phones),
        [
            (s("(555) 555-0150"), lab("work"), false),
            (s("(555) 555-0151"), lab("mobile"), false)
        ]
    );
    assert_eq!(pairs(&c.emails), [(s("dana@example.com"), lab(""), true)]);
    assert_eq!(c.addresses[0].value.country, "United States of America");
    assert!(c.addresses[0].preferred);
    assert_eq!(c.notes, "First line\r\nSecond line, with = sign: 1=1");
}

#[test]
fn android_21_card_with_utf8_quoted_printable() {
    let c = card("07").contact().clone();
    assert_eq!(c.display_name, "Jos\u{e9} M\u{fc}ller");
    assert_eq!(c.name.family, "M\u{fc}ller");
    assert_eq!(
        pairs(&c.phones),
        [
            (s("5550160"), lab("mobile"), true),
            (s("5550161"), custom("B\u{fc}ro"), false)
        ]
    );
    assert_eq!(c.nicknames, ["Pepe"]);
    assert_eq!(
        pairs(&c.related),
        [(
            Related {
                name: s("Robin"),
                reference: None
            },
            lab("spouse"),
            false
        )]
    );
    assert_eq!(c.birthday, Some(date(Some(1980), 4, 2)));
}

#[test]
fn old_android_card_in_latin1() {
    let c = card("14").contact().clone();
    assert_eq!(c.display_name, "Ren\u{e9}e Andr\u{e9}");
    assert_eq!(c.name.given, "Ren\u{e9}e");
    assert_eq!(c.notes, "caf\u{e9} owner");
    assert_eq!(c.birthday, Some(date(None, 11, 30)));
    assert_eq!(
        pairs(&c.dates),
        [(date(Some(2016), 2, 29), lab("anniversary"), false)]
    );
    assert_eq!(c.nicknames, ["Ren"]);
    assert_eq!(pairs(&c.emails), [(s("renee@example.com"), lab(""), true)]);
}

#[test]
fn evolution_list_is_a_mailing_list_with_members() {
    let c = card("09").contact().clone();
    assert_eq!(c.kind, Kind::MailingList);
    assert_eq!(c.display_name, "Book club");
    assert!(c.emails.is_empty());
    assert_eq!(
        c.members,
        [
            Member {
                name: s("Ann Placeholder"),
                email: s("ann@example.com"),
                uid: Some(s("ann-apple-2"))
            },
            Member {
                name: s("Demo, Kim"),
                email: s("kim@example.com"),
                uid: None
            },
        ]
    );
}

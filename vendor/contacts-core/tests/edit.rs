//! Editing a card: each test changes one thing and states by hand which lines come out different.

mod common;
use common::edit::{changed, physical, text};
use contacts_core::raw::*;
use contacts_core::*;

fn form(prefix: &str) -> (Card, Form) {
    let c = common::card(prefix);
    let f = Form::from_card(&c);
    (c, f)
}

fn lines(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}

#[test]
fn a_form_equal_to_the_card_returns_the_same_bytes() {
    for (name, bytes) in common::all_fixtures() {
        let c = Card::from_bytes(&bytes);
        let out = apply(&c, &Form::from_card(&c));
        assert_eq!(out.bytes(), &bytes[..], "{name}");
    }
}

#[test]
fn renaming_changes_n_and_the_matching_fn_only() {
    let (c, mut f) = form("01");
    f.name.given = "Jaime".into();
    let out = apply(&c, &f);
    let (old, new) = changed(&c, &out);
    assert_eq!(
        old,
        lines(&["FN:Dr. Jamie Q. Sample Jr.", "N:Sample;Jamie;Q.;Dr.;Jr."])
    );
    assert_eq!(
        new,
        lines(&["FN:Dr. Jaime Q. Sample Jr.", "N:Sample;Jaime;Q.;Dr.;Jr."])
    );
}

#[test]
fn a_custom_label_on_a_plain_line_makes_a_new_group_with_the_label_right_after() {
    let (c, mut f) = form("01");
    f.phones[0].label = Label::custom("Boat");
    let out = apply(&c, &f);
    let (old, new) = changed(&c, &out);
    assert_eq!(old, lines(&["TEL;TYPE=CELL:+1 555-0100"]));
    assert_eq!(
        new,
        lines(&["item6.TEL:+1 555-0100", "item6.X-ABLabel:Boat"])
    );
    assert_eq!(out.contact().phones[0].label, Label::custom("Boat"));
}

#[test]
fn removing_an_entry_removes_its_group_lines() {
    let (c, mut f) = form("01");
    f.phones.remove(1);
    let (old, new) = changed(&c, &apply(&c, &f));
    assert_eq!(
        old,
        lines(&["item2.TEL:+1 555-0101", "item2.X-ABLabel:Cabin"])
    );
    assert!(new.is_empty());
}

#[test]
fn non_ascii_text_in_a_21_card_becomes_quoted_printable_with_a_charset() {
    let (c, mut f) = form("06");
    f.name.given = "Zoë".into();
    let (old, new) = changed(&c, &apply(&c, &f));
    assert_eq!(
        old,
        lines(&["N;LANGUAGE=en-us:Mockup;Dana", "FN:Dana Mockup"])
    );
    assert_eq!(
        new,
        lines(&[
            "N;LANGUAGE=en-us;ENCODING=QUOTED-PRINTABLE;CHARSET=UTF-8:Mockup;Zo=C3=AB;;=",
            ";",
            "FN;ENCODING=QUOTED-PRINTABLE;CHARSET=UTF-8:Zo=C3=AB Mockup",
        ])
    );
}

#[test]
fn long_values_fold_at_75_octets_never_inside_a_character() {
    let (c, mut f) = form("01");
    // "NOTE:" is 5 octets; 69 letters make 74, so the 4-octet emoji would straddle octet 75.
    f.notes = format!("{}😀tail", "a".repeat(69));
    let out = apply(&c, &f);
    let note = physical(&out)
        .into_iter()
        .position(|l| l.starts_with(b"NOTE:"))
        .unwrap();
    let phys = physical(&out);
    assert_eq!(
        phys[note],
        format!("NOTE:{}\r\n", "a".repeat(69)).into_bytes()
    );
    assert_eq!(phys[note + 1], " 😀tail\r\n".as_bytes());
    assert_eq!(out.contact().notes, f.notes);
}

#[test]
fn lines_without_a_final_line_ending_and_mixed_endings_survive() {
    let (c, mut f) = form("12");
    f.emails[0].value = "alex@new.example.com".into();
    let out = apply(&c, &f);
    let (old, new) = changed(&c, &out);
    assert_eq!(old, lines(&["EMAIL:alex@example.com"]));
    assert_eq!(new, lines(&["EMAIL:alex@new.example.com"]));
    assert!(out.bytes().ends_with(b"END:VCARD"));
    // The CRLF of the edited line is kept.
    assert!(
        out.bytes()
            .windows(30)
            .any(|w| w == b"EMAIL:alex@new.example.com\r\nEM")
    );
}

#[test]
fn a_new_card_is_30_with_a_fresh_uid() {
    let mut f = Form::default();
    f.name.given = "Kim".into();
    f.name.family = "Placeholder".into();
    f.emails
        .push(Item::new("kim@example.com".into(), Label::known("home")));
    f.phones
        .push(Item::new("555 0100".into(), Label::custom("Studio")));
    let a = new_card(&f);
    let b = new_card(&f);
    let t = text(&a);
    assert!(t.starts_with("BEGIN:VCARD\r\nVERSION:3.0\r\nUID:"), "{t}");
    assert!(t.contains("FN:Kim Placeholder\r\n") && t.contains("N:Placeholder;Kim;;;\r\n"));
    assert!(t.contains("EMAIL;TYPE=HOME:kim@example.com\r\n"));
    assert!(
        t.contains("item1.TEL:555 0100\r\nitem1.X-ABLabel:Studio\r\nEND:VCARD\r\n"),
        "{t}"
    );
    assert_eq!(a.contact().display_name, "Kim Placeholder");
    assert_ne!(a.contact().uid, b.contact().uid);
    assert_eq!(a.contact().uid.len(), 36);
}

#[test]
fn unknown_lines_groups_and_order_survive_a_phone_edit() {
    let (c, mut f) = form("02");
    f.phones[0].value = "555-0000".into();
    let (old, new) = changed(&c, &apply(&c, &f));
    assert_eq!(old, lines(&["TEL;type=CELL;type=VOICE;type=pref:555-0110"]));
    assert_eq!(new, lines(&["TEL;type=CELL;type=VOICE;type=pref:555-0000"]));
}

//! Renaming a person rewrites the full name (FN) whatever shape it had, and a card with only an FN shows
//! that name in the name boxes.

use contacts_core::raw::*;
use contacts_core::*;

fn card(b: &str) -> Card {
    Card::parse(&format!(
        "BEGIN:VCARD\r\nVERSION:3.0\r\nUID:u1\r\n{b}END:VCARD\r\n"
    ))
}
fn text(c: &Card) -> String {
    String::from_utf8_lossy(c.bytes()).into_owned()
}

#[test]
fn saving_an_untouched_fn_only_card_changes_nothing() {
    let c = card("FN:Jamie Smaple\r\n");
    let e = apply(&c, &Form::from_card(&c));
    assert_eq!(e.bytes(), c.bytes());
}

#[test]
fn renaming_a_fn_only_card_writes_fn_and_n() {
    let c = card("FN:Jamie Smaple\r\n");
    let mut f = Form::from_card(&c);
    f.name.family = "Sample".into();
    assert_eq!(
        text(&apply(&c, &f)),
        "BEGIN:VCARD\r\nVERSION:3.0\r\nUID:u1\r\nFN:Jamie Sample\r\nN:Sample;Jamie;;;\r\nEND:VCARD\r\n"
    );
}

#[test]
fn org_change_leaves_a_custom_fn_alone() {
    let c = card("FN:Jamie Sample\r\nN:Sample;Jamie;Q.;;\r\nORG:Acme\r\n");
    let mut f = Form::from_card(&c);
    f.organization.name = "Initech".into();
    assert_eq!(
        text(&apply(&c, &f)),
        "BEGIN:VCARD\r\nVERSION:3.0\r\nUID:u1\r\nFN:Jamie Sample\r\nN:Sample;Jamie;Q.;;\r\nORG:Initech\r\nEND:VCARD\r\n"
    );
}

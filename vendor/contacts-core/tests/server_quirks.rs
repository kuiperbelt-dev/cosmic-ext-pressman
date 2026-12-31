//! What servers and exports do to cards: reformatted numbers, mislabeled text, TYPE lists, twin entries, tel: URIs.
use contacts_core::raw::*;
use contacts_core::*;
fn cv(v: &str, b: &str) -> Card {
    Card::parse(&format!("BEGIN:VCARD\r\nVERSION:{v}\r\n{b}END:VCARD\r\n"))
}
fn c3(b: &str) -> Card {
    cv("3.0", b)
}
fn t(c: &Card) -> String {
    String::from_utf8_lossy(c.bytes()).into_owned()
}
#[test]
fn mislabeled_utf8_edit() {
    let o = cv(
        "2.1",
        "N;CHARSET=UTF-8;ENCODING=QUOTED-PRINTABLE:M=FCller;Jan\r\n",
    );
    let mut f = Form::from_card(&o);
    f.name.given = "Petr".into();
    let r = apply(&o, &f);
    assert!(!t(&r).contains("=EF=BF=BD"), "{}", t(&r));
}
#[test]
fn tel_uri_pause() {
    let o = cv("4.0", "FN:A\r\nTEL;VALUE=uri:tel:+1-555-0100\r\n");
    let mut f = Form::from_card(&o);
    f.phones[0].value = "+1-555-0100;77".into();
    let e = apply(&o, &f);
    assert!(
        e.contact().phones[0].value.contains("77") && !edit_present(&o, &e, &o),
        "{}",
        t(&e)
    );
}
#[test]
fn shared_custom_label() {
    let o = c3("FN:A\r\nitem1.TEL:111\r\nitem1.EMAIL:a@example.com\r\nitem1.X-ABLabel:Boat\r\n");
    let mut f = Form::from_card(&o);
    f.phones[0].label = Label::custom("Car");
    let r = apply(&o, &f);
    assert_eq!(
        (
            r.contact().phones[0].label.name.as_str(),
            r.contact().emails[0].label.name.as_str()
        ),
        ("Car", "Boat")
    );
}
#[test]
fn role_org_clear() {
    let o = c3("FN:A\r\nROLE:x\r\nROLE:y\r\nORG:p\r\nORG:q\r\n");
    let mut f = Form::from_card(&o);
    f.role.clear();
    f.organization = Organization::default();
    let r = apply(&o, &f);
    assert!(r.contact().role.is_empty() && r.contact().organization.name.is_empty());
}
#[test]
fn undecodable_text_keeps_every_byte_through_an_edit_elsewhere() {
    // Labeled UTF-8, but the family holds a lone 0xFC and a lone 0x81: no character set fits, no byte may vanish.
    let raw = b"BEGIN:VCARD\r\nVERSION:3.0\r\nN;CHARSET=UTF-8:M\xFCll\x81er;Jan;;;\r\nFN:x\r\nEND:VCARD\r\n";
    let o = Card::from_bytes(raw);
    let before = o.contact().name.family.clone();
    assert_eq!(before.chars().count(), 7, "{before:?}");
    assert!(!before.contains('\u{FFFD}'));
    let mut f = Form::from_card(&o);
    f.name.given = "Petr".into();
    let r = apply(&o, &f);
    assert_eq!(r.contact().name.family, before);
    assert_eq!(r.contact().name.given, "Petr");
}
#[test]
fn quoted_type_lists_are_never_written_into_a_30_card() {
    // Toggling preferred and relabeling both rewrite the TYPE list.
    let o = c3("FN:A\r\nTEL;TYPE=\"WORK,VOICE,PREF\":111\r\n");
    let mut f = Form::from_card(&o);
    f.phones[0].preferred = false;
    assert!(t(&apply(&o, &f)).contains("TEL;TYPE=WORK,VOICE:111"));
    let o = c3("FN:A\r\nTEL;TYPE=\"WORK,VOICE\":111\r\n");
    let mut f = Form::from_card(&o);
    f.phones[0].preferred = true;
    let r = t(&apply(&o, &f));
    assert!(r.contains("TEL;TYPE=WORK,VOICE,PREF:111"), "{r}");
}

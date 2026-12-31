//! Text with a damaged byte keeps its good letters.
mod common;
use common::cards::*;
use contacts_core::raw::*;
use contacts_core::*;

const CUT: &str = "N;CHARSET=UTF-8;ENCODING=QUOTED-PRINTABLE:M=C3=BCller=C3;Jan;;;\r\n";

#[test]
fn editing_next_to_a_damaged_byte_keeps_the_good_letters() {
    let o = cv("2.1", CUT);
    let mut f = Form::from_card(&o);
    f.name.given = "Petr".into();
    let e = apply(&o, &f);
    assert!(
        e.contact().name.family.starts_with("Müller"),
        "{}",
        text(&e)
    );
    assert_eq!(e.contact().name.given, "Petr");
}

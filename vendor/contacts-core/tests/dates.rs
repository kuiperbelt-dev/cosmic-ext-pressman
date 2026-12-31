//! Dates with multi-byte characters never panic and are left out of the contact.
use contacts_core::Card;

fn card_with(line: &str) -> Card {
    Card::parse(&format!(
        "BEGIN:VCARD\r\nVERSION:3.0\r\nFN:Ana Test\r\n{line}\r\nEND:VCARD\r\n"
    ))
}

#[test]
fn a_short_date_with_a_multibyte_character_is_ignored() {
    for line in [
        "BDAY:--a\u{20ac}",
        "BDAY:--\u{20ac}ab",
        "BDAY:--0\u{e9}1",
        "BDAY:--0-\u{20ac}0",
        "ANNIVERSARY:--a\u{20ac}",
        "X-EVOLUTION-ANNIVERSARY:--a\u{20ac}",
        "X-ABDATE:--a\u{20ac}",
        "BDAY:1990\u{20ac}0402",
        "BDAY:199004\u{20ac}\u{20ac}",
    ] {
        let c = card_with(line);
        assert!(c.contact().birthday.is_none(), "{line}");
        assert!(c.contact().dates.is_empty(), "{line}");
    }
}

#[test]
fn a_day_the_month_does_not_have_is_left_out() {
    for line in [
        "BDAY:1999-02-31",
        "BDAY:19990431",
        "BDAY:--02-30",
        "BDAY:--0631",
        "BDAY:1999-02-29",
        "BDAY:19000229",
    ] {
        assert!(card_with(line).contact().birthday.is_none(), "{line}");
    }
}

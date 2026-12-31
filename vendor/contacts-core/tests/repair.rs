//! Repairs before a card goes to EDS (docs/DESIGN.md, Saving, step 3).

mod common;
use common::edit::changed;
use contacts_core::*;

fn card(body: &str) -> Card {
    Card::parse(&format!(
        "BEGIN:VCARD\r\nVERSION:3.0\r\nFN:R\r\n{body}END:VCARD\r\n"
    ))
}

#[test]
fn the_e164_parameter_is_removed_from_every_phone() {
    let c = card(
        "TEL;TYPE=CELL;X-EVOLUTION-E164=+15550100:555 0100\r\nTEL;X-EVOLUTION-E164=+15550101;TYPE=WORK:555 0101\r\nEMAIL:a@example.com\r\n",
    );
    let out = repair(&c);
    let (old, new) = changed(&c, &out);
    assert_eq!(old.len(), 2);
    assert_eq!(
        new,
        vec!["TEL;TYPE=CELL:555 0100", "TEL;TYPE=WORK:555 0101"]
    );
}

#[test]
fn a_data_uri_photo_becomes_an_encoded_photo_line() {
    let c = card("PHOTO;VALUE=uri:data:image/png;base64,AQID\r\n BA==\r\n");
    let out = repair(&c);
    let (_, new) = changed(&c, &out);
    assert_eq!(new, vec!["PHOTO;ENCODING=b;TYPE=PNG:AQIDBA=="]);
    assert_eq!(out.photo_bytes().unwrap(), vec![1, 2, 3, 4]);
}

#[test]
fn a_card_that_needs_nothing_comes_back_byte_for_byte() {
    for (name, bytes) in common::all_fixtures() {
        if name.starts_with("05") {
            continue;
        }
        let c = Card::from_bytes(&bytes);
        let out = repair(&c);
        // Only the Google fixture holds an escaped https colon.
        if name.starts_with("01") {
            assert_ne!(out.bytes(), &bytes[..]);
        } else {
            assert_eq!(out.bytes(), &bytes[..], "{name}");
        }
    }
}

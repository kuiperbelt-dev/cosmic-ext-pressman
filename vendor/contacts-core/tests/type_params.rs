//! TYPE parameters survive relabeling and "preferred" changes, quotes included.
mod common;
use common::cards::*;
use contacts_core::raw::*;
use contacts_core::*;

/// A quoted TYPE word that needs its quotes: without them the `:` or `;` ends the parameter and the number is lost.
#[test]
fn a_type_word_with_a_colon_or_semicolon_keeps_its_quotes() {
    for ty in ["\"dept:x\"", "\"a;b\"", "\"dept:x\",VOICE"] {
        let o = c3(&format!("TEL;TYPE={ty}:111\r\n"));
        assert_eq!(o.contact().phones[0].value, "111");
        let mut f = Form::from_card(&o);
        f.phones[0].preferred = true;
        let e = apply(&o, &f);
        assert_eq!(e.contact().phones[0].value, "111", "{}", text(&e));
        assert!(e.contact().phones[0].preferred);
    }
}

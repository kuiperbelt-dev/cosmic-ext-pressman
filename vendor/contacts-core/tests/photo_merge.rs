//! A picture edit merges only against a picture whose bytes are provably the base's.
mod common;
use common::cards::*;
use contacts_core::raw::*;
use contacts_core::*;

/// CardDAV keeps one link while the file behind it changes. With no stored base digest the base link is read now and
/// returns their new picture, so "nobody changed it" would always hold.
#[test]
fn their_new_picture_is_not_overwritten_without_a_base_digest() {
    let b = with_link();
    let now = disk(&[(LINK, &[5])]);
    for edit in [png(&[9]), PhotoEdit::Remove] {
        let mut f = Form::from_card(&b);
        f.photo = edit;
        let m = merge_with(
            &b,
            &f,
            &b,
            &Pictures {
                reader: &now,
                base: None,
            },
        );
        assert!(!m.is_clean());
    }
}

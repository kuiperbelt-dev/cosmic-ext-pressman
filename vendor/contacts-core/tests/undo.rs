//! Undo brings back what the edit changed, and nothing else.
mod common;
use common::cards::*;
use contacts_core::*;

const OLD: &[u8] = b"\x89PNG\r\n\x1a\nold picture";
const NEW: &[u8] = b"\x89PNG\r\n\x1a\nnew picture";

/// An edit of a card whose picture is a link, as EDS returns it. The file holds the old picture while editing begins
/// and the new one once the save has run, behind the same link.
fn replaced() -> (Edit, Card, impl Fn(&str) -> Option<Vec<u8>>) {
    let before = disk(&[(LINK, OLD)]);
    let mut e = Edit::begin(&with_link(), &before);
    e.form.photo = png(NEW);
    (e, with_link(), disk(&[(LINK, NEW)]))
}

#[test]
fn undoing_a_picture_change_restores_the_old_picture() {
    let (e, after, saved) = replaced();
    let m = e.undo(&after, &saved).against(&after, &saved);
    assert!(m.is_clean(), "{:?}", m.clashes);
    assert_eq!(
        m.form.photo,
        PhotoEdit::Replace {
            bytes: OLD.to_vec(),
            mime: "image/png".into()
        }
    );
}

#[test]
fn undoing_a_picture_removal_restores_the_old_picture() {
    let before = disk(&[(LINK, OLD)]);
    let mut e = Edit::begin(&with_link(), &before);
    e.form.photo = PhotoEdit::Remove;
    let after = c3("");
    let m = e.undo(&after, &NoPhotos).against(&after, &NoPhotos);
    assert!(m.is_clean(), "{:?}", m.clashes);
    assert!(matches!(m.form.photo, PhotoEdit::Replace { ref bytes, .. } if bytes == OLD));
}

#[test]
fn undoing_a_deletion_brings_back_parameters_and_hidden_lines() {
    let o = c3("item1.ADR;TYPE=HOME;X-P=1:;;1 A;T;;;\r\nitem1.X-ABADR:us\r\n");
    let mut e = Edit::begin(&o, &NoPhotos);
    e.form.addresses.clear();
    let saved = e.card();
    let r = text(
        &e.undo(&saved, &NoPhotos)
            .against(&saved, &NoPhotos)
            .apply(&saved),
    );
    assert!(r.contains("X-P=1") && r.contains("X-ABADR:us"), "{r}");
}

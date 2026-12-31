//! Pictures are compared by their bytes: a `file:` link says nothing (CardDAV keeps one link while the file behind
//! it changes; a local book hands out a new link).

use contacts_core::raw::*;
use contacts_core::*;
use std::collections::HashMap;

fn card(body: &str) -> Card {
    Card::parse(&format!(
        "BEGIN:VCARD\r\nVERSION:3.0\r\nFN:A\r\n{body}END:VCARD\r\n"
    ))
}
fn link(name: &str) -> Card {
    card(&format!("PHOTO;VALUE=uri:file:///d/{name}\r\n"))
}
fn png(b: &[u8]) -> PhotoEdit {
    PhotoEdit::Replace {
        bytes: b.to_vec(),
        mime: "image/png".into(),
    }
}
/// A folder of pictures: the bytes behind each link name.
fn disk(files: &[(&str, &[u8])]) -> impl Fn(&str) -> Option<Vec<u8>> {
    let m: HashMap<String, Vec<u8>> = files
        .iter()
        .map(|(n, b)| (format!("file:///d/{n}"), b.to_vec()))
        .collect();
    move |l: &str| m.get(l).cloned()
}
fn replaced(o: &Card, bytes: &[u8]) -> Card {
    let mut f = Form::from_card(o);
    f.photo = png(bytes);
    apply(o, &f)
}
fn with_photo(c: &Card, bytes: &[u8]) -> Form {
    let mut f = Form::from_card(c);
    f.photo = png(bytes);
    f
}

#[test]
fn carddav_same_link_old_bytes_means_the_edit_was_lost() {
    let o = link("p.png");
    let e = replaced(&o, &[9]);
    let lost = disk(&[("p.png", &[1])]);
    assert_eq!(edit_missing_with(&o, &e, &o, &lost), vec![Field::Photo]);
}

#[test]
fn someone_elses_picture_behind_a_new_link_is_not_my_edit() {
    let o = link("p0.png");
    let e = replaced(&o, &[9]);
    let theirs = disk(&[("p1.png", &[5])]);
    assert_eq!(
        edit_missing_with(&o, &e, &link("p1.png"), &theirs),
        vec![Field::Photo]
    );
}

#[test]
fn merge_clashes_when_someone_else_replaced_the_picture_behind_the_same_link() {
    let b = link("p.png");
    let f = with_photo(&b, &[9]);
    let changed = disk(&[("p.png", &[5])]);
    let base = Picture::of_bytes(&[1]);
    let pics = Pictures {
        reader: &changed,
        base: Some(&base),
    };
    let m = merge_with(&b, &f, &b, &pics);
    assert_eq!(
        m.clashes
            .iter()
            .map(|c| c.field.clone())
            .collect::<Vec<_>>(),
        vec![Field::Photo]
    );
}

#[test]
fn removal_clashes_with_their_new_picture_behind_the_same_link() {
    let b = link("p.png");
    let mut f = Form::from_card(&b);
    f.photo = PhotoEdit::Remove;
    let d = disk(&[("p.png", &[5])]);
    let base = Picture::of_bytes(&[1]);
    let pics = Pictures {
        reader: &d,
        base: Some(&base),
    };
    assert!(!merge_with(&b, &f, &b, &pics).is_clean());
}

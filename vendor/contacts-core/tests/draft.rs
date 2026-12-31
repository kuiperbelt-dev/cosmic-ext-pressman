//! Drafts on disk.

mod common;
use common::cards::*;
use contacts_core::{Card, Draft, DraftError, DraftState, Drafts, Edit, NoPhotos};
use std::os::unix::fs::PermissionsExt;

fn old_card() -> Card {
    Card::parse("BEGIN:VCARD\r\nVERSION:3.0\r\nFN:Old\r\nEND:VCARD\r\n")
}

/// A draft of a card whose given name became "New é" and whose note is `note`.
fn draft_with(book: &str, uid: &str, note: &str) -> Draft {
    let mut e = Edit::begin(&old_card(), &NoPhotos);
    e.form.name.given = "New \u{e9}".into();
    e.form.notes = note.into();
    e.draft(book, uid, DraftState::Editing)
}

fn draft(book: &str, uid: &str) -> Draft {
    draft_with(book, uid, "")
}

fn mode(p: &std::path::Path) -> u32 {
    std::fs::metadata(p).unwrap().permissions().mode() & 0o777
}

#[test]
fn a_draft_round_trips_with_private_permissions() {
    let t = tempfile::tempdir().unwrap();
    let dir = t.path().join("state/drafts");
    let drafts = Drafts::new(&dir);
    let d = draft("book/1", "uid with space\nand newline");
    let path = drafts.save(&d).unwrap();
    assert_eq!(mode(&dir), 0o700);
    assert_eq!(mode(&path), 0o600);
    assert_eq!(
        drafts
            .load("book/1", "uid with space\nand newline")
            .unwrap(),
        Some(d)
    );
    assert_eq!(drafts.load("book/1", "other").unwrap(), None);
}

#[test]
fn damaged_files_are_reported_and_never_deleted() {
    let t = tempfile::tempdir().unwrap();
    let drafts = Drafts::new(t.path());
    let path = drafts.save(&draft("b", "1")).unwrap();
    let good = std::fs::read(&path).unwrap();

    // Every cut-off length: an error, never a panic, and the file stays.
    for n in 0..good.len() {
        std::fs::write(&path, &good[..n]).unwrap();
        assert!(drafts.load("b", "1").is_err(), "cut at {n}");
        assert!(drafts.delete("b", "1").is_err());
        assert!(path.exists());
    }
    // A changed byte in the card fails the checksum.
    let mut bad = good.clone();
    let at = good.windows(3).position(|w| w == b"New").unwrap();
    bad[at] = b'X';
    std::fs::write(&path, &bad).unwrap();
    assert!(matches!(drafts.load("b", "1"), Err(DraftError::Corrupt(_))));
    assert!(path.exists());
    // Garbage.
    std::fs::write(&path, [0u8, 159, 146, 150]).unwrap();
    assert!(matches!(drafts.load("b", "1"), Err(DraftError::Foreign)));
    assert!(drafts.delete("b", "1").is_err());
    assert!(path.exists());
}

#[test]
fn delete_removes_only_a_valid_draft_of_that_card() {
    let t = tempfile::tempdir().unwrap();
    let drafts = Drafts::new(t.path());
    drafts.save(&draft("b", "1")).unwrap();
    drafts.save(&draft("b", "2")).unwrap();
    assert!(drafts.delete("b", "1").unwrap());
    assert!(!drafts.delete("b", "1").unwrap());
    assert_eq!(drafts.list().drafts.len(), 1);
    assert!(drafts.load("b", "2").unwrap().is_some());
}

#[test]
fn saving_over_a_damaged_draft_keeps_the_damaged_file() {
    let t = tempfile::tempdir().unwrap();
    let drafts = Drafts::new(t.path());
    let path = drafts.save(&draft("b", "1")).unwrap();
    std::fs::write(&path, b"cosmic-ext-contacts-draft 1\nbook b\n").unwrap();
    drafts.save(&draft("b", "1")).unwrap();
    assert!(drafts.load("b", "1").unwrap().is_some());
    let kept: Vec<_> = std::fs::read_dir(t.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .filter(|n| n.contains("damaged"))
        .collect();
    assert_eq!(kept.len(), 1, "{kept:?}");
    assert_eq!(
        std::fs::read(t.path().join(&kept[0])).unwrap(),
        b"cosmic-ext-contacts-draft 1\nbook b\n"
    );
}

#[test]
fn a_draft_of_an_unknown_version_is_reported_and_left_alone() {
    let t = tempfile::tempdir().unwrap();
    let drafts = Drafts::new(t.path());
    let path = drafts.save(&draft("b", "1")).unwrap();
    let mut future = std::fs::read(&path).unwrap();
    future[b"cosmic-ext-contacts-draft ".len()] = b'2';
    std::fs::write(&path, &future).unwrap();
    assert!(matches!(drafts.load("b", "1"), Err(DraftError::UnknownVersion(v)) if v == "2"));
    assert!(matches!(
        drafts.save(&draft("b", "1")),
        Err(DraftError::UnknownVersion(_))
    ));
    assert!(drafts.delete("b", "1").is_err());
    assert_eq!(std::fs::read(&path).unwrap(), future);
    assert_eq!(std::fs::read_dir(t.path()).unwrap().count(), 1);
    let l = drafts.list();
    assert!(matches!(l.problems[0].error, DraftError::UnknownVersion(_)));
}

#[test]
fn a_reopened_draft_keeps_the_origin_of_every_entry() {
    let o = c3("TEL;TYPE=HOME:111\r\nTEL;TYPE=WORK:222\r\n");
    let mut e = Edit::begin(&o, &NoPhotos);
    e.form.phones[0].value = "999".into();
    e.form.phones.remove(1);
    e.form.phones.push(contacts_core::Item::new(
        "333".into(),
        contacts_core::Label::known("mobile"),
    ));
    let t = tempfile::tempdir().unwrap();
    let drafts = Drafts::new(t.path());
    drafts
        .save(&e.draft("b", "u", DraftState::Editing))
        .unwrap();
    let r = Edit::reopen(&drafts.load("b", "u").unwrap().unwrap());
    let origins: Vec<_> = r
        .form
        .phones
        .iter()
        .map(|p| (p.value.as_str(), p.origin))
        .collect();
    assert_eq!(origins, [("999", e.form.phones[0].origin), ("333", None)]);
    assert!(e.form.phones[0].origin.is_some());
}

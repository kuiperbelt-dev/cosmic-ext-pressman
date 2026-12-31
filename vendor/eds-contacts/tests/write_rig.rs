//! Write tests against private EDS rigs (rig/test-eds.sh). Each test starts its own rig, so the
//! tests run side by side. Every test checks what the state machine reports and what the server holds.
#![allow(dead_code)]

use std::collections::{BTreeMap, HashMap};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use async_io::Timer;
use eds_contacts::{
    Book, Config, DeleteOutcome, Event, Handle, PhotoRoots, Replaced, Save, SaveOutcome, Status,
    TakeBack, TakenBack, Tally, Unavailable,
};
use futures_lite::future;

include!("common/shared.rs");

include!("common/write.rs");

#[test]
fn a_plain_save_is_saved_and_the_server_has_it() {
    let f = Fixture::new();
    let orig = f.card(DAV, UID);
    let edited = with_note(&orig, "saved plainly");
    let card = saved_card(f.save(DAV, Some(&orig), &edited));
    assert_eq!(note_of(&card), "saved plainly");
    assert_ne!(eds_contacts::etag_of(&card), eds_contacts::etag_of(&orig));
    assert_eq!(f.server_note("book", UID).as_deref(), Some("saved plainly"));
    assert_eq!(f.proxy.count("PUT"), 1);
    f.s.logs.assert_clean();
}

#[test]
fn a_change_on_the_server_comes_back_for_a_merge_and_the_server_keeps_it() {
    let f = Fixture::new();
    let orig = f.card(DAV, UID);
    f.put_on_server(UID, &card(UID, "Bryn Theirs"));
    let out = f.save(DAV, Some(&orig), &with_note(&orig, "mine"));
    match out {
        SaveOutcome::Changed { newer } => assert!(newer.contains("FN:Bryn Theirs"), "{newer}"),
        other => panic!("{other:?}"),
    }
    let server = f.rig.server_card("book", UID).unwrap();
    assert!(
        server.contains("FN:Bryn Theirs") && !server.contains("NOTE:mine"),
        "{server}"
    );
}

#[test]
fn a_local_book_that_changed_after_editing_began_returns_the_newer_card() {
    let f = Fixture::new();
    let uid = "rig-local-00000";
    let orig = f.card(LOCAL, uid);
    let other = with_note(&orig, "somebody else");
    assert_eq!(
        note_of(&saved_card(f.save(LOCAL, Some(&orig), &other))),
        "somebody else"
    );
    let out = f.save(LOCAL, Some(&orig), &with_note(&orig, "mine"));
    match out {
        SaveOutcome::Changed { newer } => assert_eq!(note_of(&newer), "somebody else"),
        other => panic!("{other:?}"),
    }
    let now = recv(&f.s.handle.read_card(LOCAL, uid), 30)
        .unwrap()
        .unwrap();
    assert_eq!(note_of(&now), "somebody else");
}

#[test]
fn an_offline_save_waits_then_reaches_the_server_after_reconnecting() {
    let mut f = Fixture::new();
    let orig = f.card(DAV, UID);
    let edited = with_note(&orig, "written offline");
    f.go_offline();
    let out = f.save(DAV, Some(&orig), &edited);
    match &out {
        SaveOutcome::WaitingToSync { card } => assert_eq!(note_of(card), "written offline"),
        other => panic!("{other:?}"),
    }
    assert_eq!(
        f.server_note("book", UID).as_deref(),
        Some("Made-up contact number 1.")
    );
    assert_eq!(f.proxy.count("PUT"), 0);
    f.go_online();
    let card = saved_card(f.verify_until_settled(DAV, Some(&orig), &edited));
    assert_eq!(note_of(&card), "written offline");
    assert_eq!(
        f.server_note("book", UID).as_deref(),
        Some("written offline")
    );
}

#[test]
fn a_queued_edit_that_loses_to_a_newer_server_version_is_reported_replaced() {
    let mut f = Fixture::new();
    let orig = f.card(DAV, UID);
    let edited = with_note(&orig, "queued and lost");
    f.go_offline();
    assert!(matches!(
        f.save(DAV, Some(&orig), &edited),
        SaveOutcome::WaitingToSync { .. }
    ));
    f.put_on_server(UID, &card(UID, "Bryn Theirs"));
    f.go_online();
    match f.verify_until_settled(DAV, Some(&orig), &edited) {
        SaveOutcome::ReplacedByNewer { newer } => {
            assert!(newer.contains("FN:Bryn Theirs"), "{newer}")
        }
        other => panic!("{other:?}"),
    }
    let server = f.rig.server_card("book", UID).unwrap();
    assert!(
        server.contains("FN:Bryn Theirs") && !server.contains("queued and lost"),
        "{server}"
    );
}

#[test]
fn a_new_card_the_server_keeps_refusing_is_refused_and_eds_copy_removed() {
    let mut f = Fixture::new();
    let fresh = card(NEW_UID, "Newly Made");
    f.go_offline();
    assert!(matches!(
        f.save(DAV, None, &fresh),
        SaveOutcome::WaitingToSync { .. }
    ));
    f.proxy.set(Mode::RefuseWrites(400));
    f.go_online();
    match f.verify_until_settled(DAV, None, &fresh) {
        SaveOutcome::RefusedByServer {
            local_copy_removed, ..
        } => assert!(local_copy_removed),
        other => panic!("{other:?}"),
    }
    assert_eq!(f.rig.server_card("book", NEW_UID), None);
    assert_eq!(recv(&f.s.handle.read_card(DAV, NEW_UID), 30), Ok(None));
    // Without the stuck card the book syncs again.
    f.proxy.set(Mode::Pass);
    let r = recv(&f.s.handle.refresh_book(DAV), 120);
    assert!(r.clean, "{r:?}");
}

#[test]
fn a_read_only_collection_refuses_a_new_card_and_an_edit_and_the_server_is_untouched() {
    let f = Fixture::new();
    let before = f.rig.server_files();
    let uid = f.s.model.cards[RO].keys().next().unwrap().clone();
    let orig = f.card(RO, &uid);
    let created = f.save(RO, None, &card("rig-ro-new1", "Newly Made"));
    match &created {
        SaveOutcome::NotSaved { reason } => {
            assert!(eds_contacts::is_permission_denied(reason), "{reason}")
        }
        other => panic!("{other:?}"),
    }
    let edited = f.save(RO, Some(&orig), &with_note(&orig, "edit"));
    assert!(matches!(edited, SaveOutcome::NotSaved { .. }), "{edited:?}");
    assert_eq!(f.rig.server_files(), before);
}

#[test]
fn a_delete_removes_the_card_from_the_server() {
    let f = Fixture::new();
    let seen = f.card(DAV, UID);
    let out = recv(&f.s.handle.delete(DAV, &seen), 120);
    assert_eq!(out, DeleteOutcome::Deleted);
    assert_eq!(f.rig.server_card("book", UID), None);
    assert_eq!(f.proxy.count("DELETE"), 1);
    assert_eq!(recv(&f.s.handle.read_card(DAV, UID), 30), Ok(None));
}

#[test]
fn what_an_import_wrote_over_comes_back_unless_it_changed_since() {
    let f = Fixture::new();
    let mut replaced = Vec::new();
    for uid in [UID, "rig-dav-00002"] {
        let old = f.card(DAV, uid);
        let written = saved_card(f.save(DAV, Some(&old), &with_note(&old, "from the file")));
        replaced.push(Replaced { written, old });
    }
    f.put_on_server("rig-dav-00002", &card("rig-dav-00002", "Bryn Theirs"));
    let mut what = taking_back(Vec::new());
    what.replaced = replaced;
    let tally = TakenBack::Done(Tally {
        restored: 1,
        kept: 1,
        ..Tally::default()
    });
    assert_eq!(recv(&f.s.handle.take_back(what.clone()), 120), tally);
    assert_eq!(
        f.server_note("book", UID).as_deref(),
        Some("Made-up contact number 1.")
    );
    assert!(
        f.rig
            .server_card("book", "rig-dav-00002")
            .unwrap()
            .contains("FN:Bryn Theirs")
    );
    // Asked a second time, what is back already counts as back.
    assert_eq!(recv(&f.s.handle.take_back(what), 120), tally);
}

/// An import of `added`, as EDS saved them, taken back where a card is the same when its text is.
fn taking_back(added: Vec<String>) -> TakeBack {
    TakeBack {
        book: DAV.into(),
        added,
        replaced: Vec::new(),
        same: Arc::new(|saved, now| note_of(saved) == note_of(now) && fn_of(saved) == fn_of(now)),
        matcher: Arc::new(|intended, stored| fn_of(intended) == fn_of(stored)),
    }
}

#[test]
fn an_import_is_taken_back_except_for_the_contacts_changed_since() {
    let f = Fixture::new();
    let saved: Vec<String> = [UID, "rig-dav-00002", "rig-dav-00003"]
        .iter()
        .map(|uid| f.card(DAV, uid))
        .collect();
    f.put_on_server("rig-dav-00002", &card("rig-dav-00002", "Bryn Theirs"));
    let tally = |removed, gone, kept| {
        TakenBack::Done(Tally {
            removed,
            gone,
            kept,
            ..Tally::default()
        })
    };
    assert_eq!(
        recv(&f.s.handle.take_back(taking_back(saved.clone())), 120),
        tally(2, 0, 1)
    );
    assert_eq!(f.rig.server_card("book", UID), None);
    assert_eq!(f.rig.server_card("book", "rig-dav-00003"), None);
    assert!(
        f.rig
            .server_card("book", "rig-dav-00002")
            .unwrap()
            .contains("FN:Bryn Theirs")
    );
    assert_eq!(
        recv(&f.s.handle.take_back(taking_back(saved)), 120),
        tally(0, 2, 1)
    );
}

#[test]
fn eds_killed_during_a_save_is_read_back_after_it_returns() {
    let mut f = Fixture::new();
    let orig = f.card(DAV, UID);
    let edited = with_note(&orig, "written across a restart");
    f.proxy.set(Mode::DelayWrites(Duration::from_millis(1500)));
    let rx = f.s.handle.save(save_of(DAV, Some(&orig), &edited));
    f.s.settle(600);
    f.rig.ctl(&["eds-kill"]);
    // The call's reply is lost. The answer comes from reading the card back once EDS returns.
    let out = recv(&rx, 200);
    let server = f.server_note("book", UID);
    match &out {
        SaveOutcome::Saved { card } => {
            assert_eq!(note_of(card), "written across a restart");
            assert_eq!(server.as_deref(), Some("written across a restart"));
        }
        // The server had not received the write yet: the draft stays and a later check settles it.
        SaveOutcome::NotSaved { .. }
        | SaveOutcome::WaitingToSync { .. }
        | SaveOutcome::Unknown { .. } => {}
        other => panic!("{other:?}"),
    }
    // The read-back waited for EDS to return instead of giving up on the dead connection.
    let lines = f.s.logs.lines();
    assert!(
        !lines.iter().any(|l| l.contains("read failed")),
        "{}",
        lines.join("\n")
    );
    f.s.settle(3000);
    let r = recv(&f.s.handle.refresh_book(DAV), 120);
    assert!(r.clean, "{r:?}");
    let card = saved_card(f.verify_until_settled(DAV, Some(&orig), &edited));
    assert_eq!(note_of(&card), "written across a restart");
    assert_eq!(
        f.server_note("book", UID).as_deref(),
        Some("written across a restart")
    );
}

/// The card with its picture line written inline (a one-pixel PNG).
fn with_inline_picture(card: &str) -> String {
    let mut out = String::new();
    for l in card.split("\r\n").filter(|l| !l.is_empty()) {
        if l.starts_with("PHOTO") {
            out.push_str(
                "PHOTO;ENCODING=b;TYPE=PNG:iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR4\r\n \
                 nGP4z8DwHwAFAAH/iZk9HQAAAABJRU5ErkJggg==\r\n",
            );
        } else {
            out.push_str(&format!("{l}\r\n"));
        }
    }
    out
}

#[test]
fn a_deleted_card_with_a_picture_comes_back_only_when_the_picture_is_inline() {
    let f = Fixture::new();
    let (uid, seen) = f.s.model.cards[LOCAL]
        .iter()
        .find(|(_, c)| c.contains("PHOTO;VALUE=uri:file:"))
        .map(|(u, c)| (u.clone(), c.clone()))
        .expect("a photo card in the local book");
    let out = recv(&f.s.handle.delete(LOCAL, &seen), 120);
    assert!(matches!(out, DeleteOutcome::Deleted), "{out:?}");
    let linked = f.save(LOCAL, None, &seen);
    assert!(matches!(linked, SaveOutcome::NotSaved { .. }), "{linked:?}");
    let inline = f.save(LOCAL, None, &with_inline_picture(&seen));
    let card = saved_card(inline);
    assert!(card.contains(&format!("UID:{uid}")), "{card}");
    assert!(card.contains("PHOTO;VALUE=uri:file:"), "{card}");
}

//! Write tests for the hard cases: other cards' refusals, temporary server answers, cards created from text
//! with an ETag, slow servers, crashes and a closed book. Private EDS rigs (rig/test-eds.sh), one per test.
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
    Book, Config, DeleteOutcome, Event, Handle, PhotoRoots, Save, SaveOutcome, Status, Unavailable,
};
use futures_lite::future;

include!("common/shared.rs");

include!("common/write.rs");

/// The server refuses one of two queued cards. The other must not be judged refused and lose EDS's copy.
/// EDS uploads the newest first and stops at the first refusal, so the good card is queued first.
#[test]
fn another_cards_refusal_does_not_remove_a_good_queued_card() {
    let mut lost = Vec::new();
    for (bad, good) in [("newa", "newb"), ("newb", "newa")] {
        let mut f = Fixture::new();
        f.go_offline();
        for (tail, name) in [(good, "Good One"), (bad, "Refused One")] {
            let c = card(&format!("rig-dav-{tail}"), name);
            assert!(matches!(
                f.save(DAV, None, &c),
                SaveOutcome::WaitingToSync { .. }
            ));
        }
        f.proxy.set(Mode::RefusePath(bad, 400));
        f.go_online();
        let uid = format!("rig-dav-{good}");
        let out = f.verify_until_settled(DAV, None, &card(&uid, "Good One"));
        let eds = recv(&f.s.handle.read_card(DAV, &uid), 30)
            .unwrap()
            .is_some();
        let server = f.rig.server_card("book", &uid).is_some();
        if !eds && !server {
            lost.push(good);
        }
        assert!(matches!(out, SaveOutcome::Saved { .. }), "{out:?}");
        assert!(server);
    }
    assert!(lost.is_empty(), "in neither EDS nor the server: {lost:?}");
}

/// Temporary answers (and 401/403) must leave the queued card queued.
#[test]
fn temporary_server_answers_keep_a_queued_new_card() {
    let mut bad = Vec::new();
    for status in [503u16, 429, 401] {
        let mut f = Fixture::new();
        let c = card(NEW_UID, "Newly Made");
        f.go_offline();
        assert!(matches!(
            f.save(DAV, None, &c),
            SaveOutcome::WaitingToSync { .. }
        ));
        f.proxy.set(Mode::RefuseWrites(status));
        f.go_online();
        let mut last = None;
        for _ in 0..3 {
            let out = recv(&f.s.handle.verify(save_of(DAV, None, &c)), 200);
            let stop = !matches!(out, SaveOutcome::WaitingToSync { .. });
            last = Some(out);
            if stop {
                break;
            }
        }
        let kept = recv(&f.s.handle.read_card(DAV, NEW_UID), 60);
        if matches!(kept, Ok(None)) || !matches!(last, Some(SaveOutcome::WaitingToSync { .. })) {
            bad.push((status, last));
        }
    }
    assert!(bad.is_empty(), "EDS's only copy was removed after {bad:?}");
}

/// Undo of a delete: the same text, ETag line included, is created again.
#[test]
fn a_card_created_again_from_text_with_its_etag_stays_on_the_server() {
    let f = Fixture::new();
    let seen = f.card(DAV, UID);
    assert_eq!(
        recv(&f.s.handle.delete(DAV, &seen), 120),
        DeleteOutcome::Deleted
    );
    let out = f.save(DAV, None, &seen);
    assert!(matches!(out, SaveOutcome::Saved { .. }), "{out:?}");
    assert!(f.rig.server_card("book", UID).is_some());
}

/// The same after one round trip through EDS, so that the text is what EDS itself writes.
#[test]
fn undoing_a_delete_of_a_card_that_went_through_eds_stays_on_the_server() {
    let f = Fixture::new();
    let orig = f.card(DAV, UID);
    let seen = saved_card(f.save(DAV, Some(&orig), &with_note(&orig, "once through EDS")));
    assert_eq!(
        recv(&f.s.handle.delete(DAV, &seen), 120),
        DeleteOutcome::Deleted
    );
    let out = f.save(DAV, None, &seen);
    assert!(matches!(out, SaveOutcome::Saved { .. }), "{out:?}");
    assert!(f.rig.server_card("book", UID).is_some());
}

/// EDS sends the Error signal after the Progress signal that ends the wait.
#[test]
fn a_refresh_whose_upload_failed_is_never_called_clean() {
    let mut f = Fixture::new();
    let orig = f.card(DAV, UID);
    f.go_offline();
    assert!(matches!(
        f.save(DAV, Some(&orig), &with_note(&orig, "stuck")),
        SaveOutcome::WaitingToSync { .. }
    ));
    f.proxy.set(Mode::RefuseWrites(503));
    f.go_online();
    f.s.settle(2000);
    let (mut clean, n) = (0, 60);
    for _ in 0..n {
        if recv(&f.s.handle.refresh_book(DAV), 60).clean {
            clean += 1;
        }
    }
    assert_eq!(clean, 0);
}

/// A create whose reply is lost: the server has the card, so "nothing was written" is wrong.
#[test]
fn a_create_cut_off_by_an_eds_crash_is_not_called_unsaved() {
    let mut f = Fixture::new();
    f.proxy.set(Mode::DelayWrites(Duration::from_millis(5000)));
    let rx =
        f.s.handle
            .save(save_of(DAV, None, &card(NEW_UID, "Newly Made")));
    f.s.settle(600);
    f.rig.ctl(&["eds-kill"]);
    let out = recv(&rx, 200);
    f.s.settle(6000);
    let server = f.rig.server_card("book", NEW_UID).is_some();
    assert!(
        !(server && matches!(out, SaveOutcome::NotSaved { .. })),
        "{out:?} {}",
        f.s.logs.lines().join("\n")
    );
}

/// What the direct call says: the status is in the D-Bus error name, whatever the language.
/// The proposed rule: a queued card is removed and created again while online, so the answer is its own.
/// Undo of a delete in a book that has a second, identical history: copy to another book of the same server kind
/// is the same case. Here: undone while offline, then synced.
#[test]
fn undoing_a_delete_offline_survives_the_sync() {
    let mut f = Fixture::new();
    let orig = f.card(DAV, UID);
    let seen = saved_card(f.save(DAV, Some(&orig), &with_note(&orig, "once through EDS")));
    assert_eq!(
        recv(&f.s.handle.delete(DAV, &seen), 120),
        DeleteOutcome::Deleted
    );
    f.go_offline();
    let queued = f.save(DAV, None, &seen);
    assert!(
        matches!(queued, SaveOutcome::WaitingToSync { .. }),
        "{queued:?}"
    );
    f.go_online();
    let out = f.verify_until_settled(DAV, None, &seen);
    assert!(matches!(out, SaveOutcome::Saved { .. }), "{out:?}");
    assert!(
        f.rig.server_card("book", UID).is_some(),
        "the app deleted the card from the server"
    );
    assert_eq!(f.proxy.count("DELETE"), 1, "only the user's own delete");
}

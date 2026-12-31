//! Tests against a private EDS (rig/test-eds.sh). Run with `rig/test-eds.sh test`.
//! A missing EDS, D-Bus or Radicale fails the run with what to install; nothing is skipped.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use async_io::Timer;
use eds_contacts::{
    Book, Config, Event, Handle, PhotoError, PhotoRoots, Status, Unavailable, read_photo_in,
};
use futures_lite::future;

// ------------------------------------------------------------------------------------------ rig

include!("common/shared.rs");

fn card(uid: &str, name: &str) -> String {
    format!("BEGIN:VCARD\r\nVERSION:3.0\r\nUID:{uid}\r\nFN:{name}\r\nN:{name};;;;\r\nEND:VCARD\r\n")
}

// ---------------------------------------------------------------------------------------- tests

#[test]
fn first_load_delivers_every_book_with_full_cards() {
    let rig = Rig::start(&[]);
    let mut s = Session::new(&rig);
    s.all_loaded(&[LOCAL, DAV, RO]);
    s.wait("the locked book to report", 30, |m| {
        m.books
            .get(LOCKED)
            .is_some_and(|b| b.status == Status::NeedsSignIn)
    });
    s.wait("the other books to be ready", 30, |m| {
        [LOCAL, DAV, RO]
            .iter()
            .all(|b| m.books.get(*b).is_some_and(|b| b.status == Status::Ready))
    });

    let m = &s.model;
    assert_eq!(m.available, 1);
    let local = &m.books[LOCAL];
    assert!(local.writable);
    assert_eq!(local.account, "");
    let dav = &m.books[DAV];
    assert_eq!(
        (dav.name.as_str(), dav.account.as_str(), dav.writable),
        ("Writable", "Rig account", true)
    );
    let ro = &m.books[RO];
    assert_eq!((ro.name.as_str(), ro.writable), ("Read only", false));
    let locked = &m.books[LOCKED];
    assert_eq!(
        (locked.account.as_str(), locked.status),
        ("Locked account", Status::NeedsSignIn)
    );

    // 12 made-up cards and 4 photo cards; 12; 3; and none from the server that needs a login.
    assert_eq!(m.count(LOCAL), 16);
    assert_eq!(m.count(DAV), 12);
    assert_eq!(m.count(RO), 3);
    assert_eq!(m.count(LOCKED), 0);

    // The whole card arrives, not a summary.
    let first = &m.cards[LOCAL]["rig-local-00000"];
    assert_eq!(fn_of(first), "Alder Ashgrove");
    for line in [
        "N:Ashgrove;Alder;;;",
        "ORG:Ashgrove Works",
        "NOTE:Made-up contact number 0.",
        "CATEGORIES:Book club",
        "EMAIL;TYPE=INTERNET,HOME:alder.ashgrove0@example.test",
    ] {
        assert!(first.contains(line), "missing {line:?} in {first}");
    }
    s.logs.assert_clean();
    assert!(doc_portal_mounted());
}

#[test]
fn a_card_changed_on_the_server_arrives_after_a_refresh() {
    let rig = Rig::start(&[]);
    let mut s = Session::new(&rig);
    s.all_loaded(&[LOCAL, DAV, RO]);
    let before = s.model.cards[DAV]["rig-dav-00001"].clone();
    assert_eq!(fn_of(&before), "Bryn Hartsedge");

    // Changed, added and removed behind EDS's back.
    let changed = card("rig-dav-00001", "Bryn Renamed");
    assert!(matches!(
        rig.dav("PUT", "/u/book/rig-dav-00001.vcf", &changed),
        200 | 201 | 204
    ));
    let added = card("rig-dav-new", "Newly Added");
    assert_eq!(rig.dav("PUT", "/u/book/rig-dav-new.vcf", &added), 201);
    assert_eq!(rig.dav("DELETE", "/u/book/rig-dav-00002.vcf", ""), 200);
    s.handle.refresh();

    s.wait("the server's changes", 30, |m| {
        let c = &m.cards[DAV];
        c.get("rig-dav-00001")
            .is_some_and(|c| fn_of(c) == "Bryn Renamed")
            && c.contains_key("rig-dav-new")
            && !c.contains_key("rig-dav-00002")
    });
    assert_eq!(s.model.count(DAV), 12);
    s.logs.assert_clean();
}

#[test]
fn eds_killed_and_restarted_recovers_without_duplicate_or_lost_cards() {
    let rig = Rig::start(&[]);
    let mut s = Session::new(&rig);
    s.all_loaded(&[LOCAL, DAV, RO]);
    let local_before = s.model.cards[LOCAL].clone();
    let dav_before = s.model.cards[DAV].clone();

    // A card deleted on the server while EDS is down must be reported as removed after the restart.
    rig.ctl(&["eds-kill"]);
    s.wait("the loss to be noticed", 30, |m| {
        m.unavailable.contains(&Unavailable::ServiceLost)
    });
    s.wait("EDS to come back", 60, |m| m.available >= 2);
    s.wait("every book to load again", 60, |m| {
        [LOCAL, DAV, RO]
            .iter()
            .all(|b| m.first_loads.get(*b).copied().unwrap_or(0) >= 2)
    });

    // The model panics on a duplicate add; here the contents must also be what they were.
    assert_eq!(s.model.cards[LOCAL], local_before);
    assert_eq!(s.model.cards[DAV], dav_before);
    assert_eq!(s.model.books.len(), 4, "books are not announced again");
    s.logs.assert_clean();
}

#[test]
fn a_server_that_goes_away_keeps_its_cards_and_returns() {
    let rig = Rig::start(&[]);
    let mut s = Session::new(&rig);
    s.all_loaded(&[LOCAL, DAV, RO]);
    rig.ctl(&["radicale-stop", "open"]);
    s.handle.refresh();
    s.settle(3000);
    assert_eq!(
        s.model.count(DAV),
        12,
        "cached cards stay while the server is down"
    );
    assert_eq!(s.model.count(RO), 3);
    eprintln!(
        "TIMING with the server down: dav status {:?}",
        s.model.books[DAV].status
    );

    rig.ctl(&["radicale-start", "open"]);
    assert!(matches!(
        rig.dav(
            "PUT",
            "/u/book/rig-dav-back.vcf",
            &card("rig-dav-back", "Back Again")
        ),
        201
    ));
    s.handle.refresh();
    s.wait("the card added while the client was cut off", 30, |m| {
        m.cards[DAV].contains_key("rig-dav-back")
    });
    assert_eq!(s.model.books[DAV].status, Status::Ready);
    s.logs.assert_clean();
}

#[test]
fn a_session_leaves_every_card_byte_identical_and_makes_only_read_calls() {
    let rig = Rig::start(&[]);
    // EDS caches the server's books on first open; take that out of the comparison.
    {
        let mut warm = Session::new(&rig);
        warm.all_loaded(&[LOCAL, DAV, RO]);
        warm.handle.refresh();
        warm.settle(1500);
    }
    let books = [LOCAL, DAV, RO];
    let before: Vec<String> = books.iter().map(|b| rig.dump(b)).collect();
    let server_before = rig.server_files();
    assert!(!server_before.is_empty());

    let mut monitor = Command::new("dbus-monitor")
        .args(["--address", &rig.bus(), "type='method_call'"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let calls = spawn_call_reader(&mut monitor);
    std::thread::sleep(Duration::from_millis(500));

    let mut s = Session::new(&rig);
    s.all_loaded(&books);
    s.handle.refresh();
    s.settle(2500);
    drop(s);
    std::thread::sleep(Duration::from_millis(300));
    monitor.kill().unwrap();
    monitor.wait().unwrap();

    let after: Vec<String> = books.iter().map(|b| rig.dump(b)).collect();
    assert_eq!(
        before, after,
        "EDS holds different cards after a view session"
    );
    assert!(before.iter().all(|d| !d.is_empty()));
    assert_eq!(
        rig.server_files(),
        server_before,
        "the server's files changed"
    );

    let calls = calls.lock().unwrap().clone();
    let us = calls
        .iter()
        .find(|c| c.member == "ListNames")
        .expect("our first call")
        .sender
        .clone();
    let ours: HashSet<String> = calls
        .iter()
        .filter(|c| c.sender == us)
        .map(|c| c.member.clone())
        .collect();
    let allowed: HashSet<String> = [
        "Hello",
        "AddMatch",
        "RemoveMatch",
        "ListNames",
        "ListActivatableNames",
        "GetNameOwner",
        "Get",
        "GetManagedObjects",
        "OpenAddressBook",
        "Open",
        "Close",
        "Refresh",
        "GetView",
        "SetFlags",
        "Start",
        "Stop",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    let extra: Vec<&String> = ours.difference(&allowed).collect();
    assert!(
        extra.is_empty(),
        "calls outside the read-only list: {extra:?}"
    );
    for needed in [
        "OpenAddressBook",
        "Open",
        "GetView",
        "Start",
        "GetManagedObjects",
        "Refresh",
    ] {
        assert!(ours.contains(needed), "never called {needed}: {ours:?}");
    }
}

#[derive(Clone)]
struct SeenCall {
    sender: String,
    member: String,
}

fn spawn_call_reader(monitor: &mut Child) -> Arc<Mutex<Vec<SeenCall>>> {
    let out = monitor.stdout.take().unwrap();
    let calls = Arc::new(Mutex::new(Vec::new()));
    let sink = calls.clone();
    std::thread::spawn(move || {
        let mut pending: Option<String> = None;
        for line in BufReader::new(out).lines().map_while(Result::ok) {
            if line.starts_with("method call") {
                pending = line
                    .split(" sender=")
                    .nth(1)
                    .and_then(|r| r.split(' ').next())
                    .map(str::to_string);
            }
            if let (Some(sender), Some(member)) = (&pending, line.split("member=").nth(1)) {
                sink.lock().unwrap().push(SeenCall {
                    sender: sender.clone(),
                    member: member.trim().to_string(),
                });
                pending = None;
            }
        }
    });
    calls
}

#[test]
fn photos_resolve_to_files_inside_edss_folders_only() {
    let rig = Rig::start(&[]);
    let mut s = Session::new(&rig);
    s.all_loaded(&[LOCAL]);
    let roots = rig.photo_roots();
    let link = |uid: &str| -> String {
        let c = &s.model.cards[LOCAL][uid];
        let unfolded = c.replace("\r\n ", "").replace("\n ", "");
        let line = unfolded
            .lines()
            .find(|l| l.starts_with("PHOTO"))
            .unwrap_or_else(|| panic!("no photo in {c}"))
            .to_string();
        line.split_once(':').unwrap().1.trim().to_string()
    };
    // EDS moved the inline picture into a file and sent a link to it.
    let inline = link("rig-photo-inline");
    assert!(inline.starts_with("file://"), "{inline}");
    let bytes = read_photo_in(&roots, &inline, 1 << 20).unwrap();
    assert_eq!(&bytes[..4], &[0x89, b'P', b'N', b'G']);
    assert_eq!(
        read_photo_in(&roots, &inline, 10),
        Err(PhotoError::TooLarge)
    );
    assert_eq!(
        read_photo_in(&roots, &link("rig-photo-web"), 1 << 20),
        Err(PhotoError::NotLocal)
    );
    assert_eq!(
        read_photo_in(&roots, &link("rig-photo-outside"), 1 << 20),
        Err(PhotoError::Outside)
    );
    assert!(!s.model.cards[LOCAL]["rig-photo-none"].contains("PHOTO"));
}

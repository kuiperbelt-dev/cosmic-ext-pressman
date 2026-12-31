//! Setting printers up, against a private CUPS server and made-up printers.

mod rig;

use pressman_core::region::{A4, LETTER};
use pressman_core::{
    AddError, Bus, Choice, Client, Error, Found, LookupError, Progress, Quality, Sides, Stored,
};
use rig::{Rig, wait};
use std::time::Duration;

fn client(rig: &Rig) -> Client {
    rig.client()
        .with_user_options(rig.path(".cups/lpoptions"))
        .with_region_paper(Some(A4))
}

/// A printer that needs no driver and prints at once.
fn quick(rig: &Rig, name: &str) -> String {
    rig.device(name, &["--everywhere", "--seconds-per-page", "0.1"])
}

fn found(name: &str, address: &str) -> Found {
    Found {
        name: name.into(),
        address: address.into(),
        ..Found::default()
    }
}

fn names(client: &Client) -> Vec<String> {
    let mut names: Vec<String> = client
        .printers()
        .unwrap()
        .into_iter()
        .map(|p| p.name)
        .collect();
    names.sort();
    names
}

/// Prints with plain `lp` and returns what reached the printer in `device`.
fn printed(rig: &Rig, queue: &str, device: &str, title: &str) -> String {
    // Two pages: CUPS sends a single page as one-sided, whatever is set.
    rig.send_pages(queue, title, 2);
    let mut line = None;
    wait("the printer to get it", || {
        let log = std::fs::read_to_string(rig.path(&format!("{device}/jobs.log")));
        let named = format!("name={title}");
        line = log
            .unwrap_or_default()
            .lines()
            .find(|l| l.ends_with(&named))
            .map(str::to_owned);
        line.is_some()
    });
    line.unwrap()
}

#[test]
fn a_printer_is_added_set_up_and_removed() {
    let rig = Rig::start(&["--no-printers"]);
    let client = client(&rig);
    let desk = found("Desk #1", &quick(&rig, "desk"));

    let queue = client.add(&Bus::Off, &desk).unwrap();
    assert_eq!(queue, "Desk_1");
    let sent = printed(&rig, &queue, "desk", "One.pdf");
    assert!(sent.contains("media=iso_a4_210x297mm"), "{sent}");
    wait("the queue to empty", || {
        client.waiting_jobs(&queue).unwrap() == 0
    });

    let letter = client.choose(&queue, &Choice::Paper(LETTER.into()));
    assert_eq!(letter.unwrap(), Stored::Server);
    client
        .choose(&queue, &Choice::Sides(Sides::LongEdge))
        .unwrap();
    let sent = printed(&rig, &queue, "desk", "Two.pdf");
    assert!(sent.contains("media=na_letter_8.5x11in"), "{sent}");
    assert!(sent.contains("sides=two-sided-long-edge"), "{sent}");
    // A second one of the name gets its own queue and leaves the first alone.
    let other = client.add(&Bus::Off, &found("desk #1", &quick(&rig, "two")));
    assert_eq!(other.unwrap(), "desk_1_2");
    client.choose(&queue, &Choice::Default).unwrap();

    wait("the queue to empty", || {
        client.waiting_jobs(&queue).unwrap() == 0
    });
    client.pause(&queue).unwrap();
    rig.send_pages(&queue, "Waiting.pdf", 1);
    assert_eq!(client.waiting_jobs(&queue).unwrap(), 1);
    assert_eq!(client.waiting_jobs("desk_1_2").unwrap(), 0);
    client.remove(&queue).unwrap();
    assert_eq!(names(&client), ["desk_1_2"]);
    let kept = std::fs::read_to_string(rig.path(".cups/lpoptions")).unwrap();
    assert!(!kept.contains("Desk_1"), "{kept}");
}

#[test]
fn a_failed_add_leaves_no_queue() {
    let rig = Rig::start(&["--no-printers"]);
    let client = client(&rig);
    // It takes PDF and PCL but says nothing an IPP Everywhere printer says.
    let old = found("Old", &rig.device("old", &[]));
    assert!(matches!(
        client.add(&Bus::Off, &old),
        Err(AddError::NeedsDriver)
    ));
    let gone = found("Gone", "ipp://127.0.0.1:9/ipp/print");
    assert!(matches!(
        client.add(&Bus::Off, &gone),
        Err(AddError::NoAnswer)
    ));
    assert!(names(&client).is_empty());
}

#[test]
fn without_rights_the_choice_is_the_users_own() {
    let rig = Rig::start(&["--not-admin", "--kind", "front-room=laser"]);
    let client = client(&rig);
    let desk = found("Desk", &quick(&rig, "desk"));
    assert!(matches!(
        client.add(&Bus::Off, &desk),
        Err(AddError::NotAllowed)
    ));
    assert_eq!(names(&client), ["front-room"]);
    let stored = client.choose("front-room", &Choice::Paper(A4.into()));
    assert_eq!(stored.unwrap(), Stored::User);
    assert_eq!(
        client.setup("front-room").unwrap().paper.as_deref(),
        Some(A4)
    );
}

#[test]
fn one_device_seen_many_ways_is_listed_once() {
    let rig = Rig::start(&["--no-printers"]);
    let line = |uri: &str, name: &str| {
        format!("network {uri} \"Acme Jet\" \"{name}\" \"MFG:Acme;MDL:Jet;\" \"\"\n")
    };
    let seen = [
        line("dnssd://Jet%20Hall._ipp._tcp.local/?uuid=aa-1", "Jet Hall"),
        line("ipps://Jet%20Hall._ipps._tcp.local/", "Jet Hall"),
        line("implicitclass://Jet_Hall/", "Jet Hall"),
        // Another of the same model is another device.
        line(
            "dnssd://Jet%20Attic._ipp._tcp.local/?uuid=bb-2",
            "Jet Attic",
        ),
    ];
    std::fs::write(rig.path("devices"), seen.concat()).unwrap();
    let discovery = client(&rig).discover(Bus::Off);
    let mut list = Vec::new();
    // Until the news that it has finished.
    while let Progress::Found(now) = discovery.next(Duration::from_secs(30)).expect("news") {
        list = now;
    }
    let mut names: Vec<&str> = list.iter().map(|f| f.name.as_str()).collect();
    names.sort();
    assert_eq!(names, ["Jet Attic", "Jet Hall"]);
}

#[test]
fn an_address_without_a_printer_is_told_apart() {
    let rig = Rig::start(&["--no-printers"]);
    let client = client(&rig);
    let silent = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = silent.local_addr().unwrap().port();
    std::thread::spawn(move || silent.incoming().for_each(drop));
    let at = |text: &str| client.printer_at(&Bus::Off, text);
    assert_eq!(
        at(&format!("127.0.0.1:{port}")),
        Err(LookupError::NotAPrinter)
    );
    assert_eq!(at("127.0.0.1:9"), Err(LookupError::NoAnswer));
    assert_eq!(at("not an address"), Err(LookupError::NotAnAddress));
    let desk = quick(&rig, "desk");
    assert_eq!(at(&desk).unwrap().address, desk);
}

#[test]
fn a_queue_cups_browsed_makes_keeps_its_setup_when_made_anew() {
    let rig = Rig::start(&["--no-printers"]);
    let client = client(&rig);
    let address = quick(&rig, "desk");
    // Marked the way cups-browsed marks its queues.
    let make = || {
        rig.lpadmin(&["-p", "Hall", "-E", "-v", &address, "-m", "everywhere"]);
        rig.lpadmin(&["-p", "Hall", "-o", "cups-browsed-default=true"]);
    };
    make();
    client
        .choose("Hall", &Choice::Sides(Sides::LongEdge))
        .unwrap();
    // Gone from the server alone, as after a restart: the user's file stays.
    rig.lpadmin(&["-x", "Hall"]);
    make();
    let setup = client.setup("Hall").unwrap();
    assert_eq!(setup.sides, Some(Sides::LongEdge));
    let sent = printed(&rig, "Hall", "desk", "Again.pdf");
    assert!(sent.contains("sides=two-sided-long-edge"), "{sent}");
}

#[test]
fn an_ordinary_job_arrives_with_the_photo_settings() {
    let rig = Rig::start(&["--no-printers"]);
    let client = client(&rig);
    let address = rig.device(
        "photo",
        &["--everywhere", "--photo", "--seconds-per-page", "0.1"],
    );
    let queue = client.add(&Bus::Off, &found("Photo", &address)).unwrap();
    for choice in [
        Choice::Paper("na_index-4x6_4x6in".into()),
        Choice::PaperType("PhotographicGlossy".into()),
        Choice::Borderless(true),
        Choice::Quality(Quality::High),
    ] {
        client.choose(&queue, &choice).unwrap();
    }
    let sent = printed(&rig, &queue, "photo", "Cat.pdf");
    let wanted = "size=10160x15240 sides=one-sided color=color type=photographic-glossy quality=5";
    assert!(sent.contains(wanted), "{sent}");
    assert!(sent.contains("margin=0 "), "{sent}");
    let setup = client.setup(&queue).unwrap();
    assert_eq!(setup.paper.as_deref(), Some("na_index-4x6_4x6in"));
    assert!(setup.borderless);
}

#[test]
fn a_setting_changed_while_printing_leaves_the_job_alone() {
    let rig = Rig::start(&["--no-printers"]);
    let client = client(&rig);
    let address = rig.device("desk", &["--everywhere", "--seconds-per-page", "1"]);
    let queue = client.add(&Bus::Off, &found("Desk", &address)).unwrap();
    printed(&rig, &queue, "desk", "Long.pdf");
    let changed = client.choose(&queue, &Choice::Sides(Sides::LongEdge));
    assert!(matches!(changed, Err(pressman_core::Error::Printing)));
    wait("the queue to empty", || {
        client.waiting_jobs(&queue).unwrap() == 0
    });
    let log = std::fs::read_to_string(rig.path("desk/jobs.log")).unwrap();
    assert_eq!(log.matches("name=Long.pdf").count(), 1, "{log}");
}

#[test]
fn a_printer_that_is_slow_to_answer_keeps_its_queue() {
    let rig = Rig::start(&["--no-printers"]);
    let client = client(&rig).with_add_limit(Duration::from_secs(1));
    let address = rig.device("desk", &["--everywhere", "--answer-after", "3"]);
    let added = client.add(&Bus::Off, &found("Desk", &address));
    assert!(matches!(added, Err(AddError::NotYet)), "{added:?}");
    let removed = client.remove("Desk");
    assert!(matches!(removed, Err(Error::StillAdding)), "{removed:?}");
    wait("the server to finish adding it", || {
        let model = client.setup("Desk").ok().and_then(|s| s.model);
        model.is_some_and(|m| m.contains("IPP Everywhere"))
    });
    client.remove("Desk").unwrap();
}

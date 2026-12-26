//! Every control against a private CUPS server.

mod rig;

use print_queue_core::words::{JobStatus, PrinterStatus, job_title};
use print_queue_core::{Error, JobState, Kind, Which, job_controls, printer_controls};
use rig::{PRINTER, Rig, wait};

fn printer(rig: &Rig) -> print_queue_core::Printer {
    rig.client()
        .printers()
        .unwrap()
        .into_iter()
        .find(|p| p.name == PRINTER)
        .unwrap()
}

/// A job on the printer and `waiting` more behind it.
fn busy_with(rig: &Rig, waiting: usize) -> (i32, Vec<i32>) {
    let first = rig.send("Printing.pdf");
    rig.wait_for_state(first, JobState::Processing);
    let rest = (0..waiting)
        .map(|i| rig.send(&format!("Waiting {i}.pdf")))
        .collect();
    (first, rest)
}

#[test]
fn printers_and_jobs_are_read() {
    let rig = Rig::start(&["--printer", PRINTER, "--printer", "attic"]);
    let mut printers = rig.client().printers().unwrap();
    printers.sort_by(|a, b| a.name.cmp(&b.name));
    let names: Vec<_> = printers
        .iter()
        .map(|p| (p.name.as_str(), p.title.as_str()))
        .collect();
    assert_eq!(names, [("attic", "attic"), (PRINTER, PRINTER)]);
    assert_eq!(PrinterStatus::of(&printers[1]), PrinterStatus::Ready);
    assert!(printer_controls(&printers[1]).pause);
    assert!(rig.client().jobs(Which::Queue).unwrap().is_empty());

    let id = rig.send("Trip plan.pdf");
    rig.wait_for_state(id, JobState::Processing);
    let job = rig.job(id);
    assert_eq!(job.printer, PRINTER);
    assert_eq!(job.title.as_deref(), Some("Trip plan.pdf"));
    assert!(job.mine);
    assert_eq!(
        (job.priority, job.copies, job.size_bytes),
        (50, 1, Some(1024))
    );
    assert_eq!(job.format.as_deref(), Some("application/postscript"));
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap();
    assert!((job.created.unwrap() - now.as_secs() as i64).abs() < 60);
    wait("the page to be counted", || rig.job(id).pages_done == 1);
    assert_eq!(PrinterStatus::of(&printer(&rig)), PrinterStatus::Printing);

    rig.device_busy(false);
    rig.wait_for_state(id, JobState::Completed);
    let finished = rig.client().jobs(Which::Finished).unwrap();
    assert_eq!(finished.iter().map(|j| j.id).collect::<Vec<_>>(), [id]);
    assert!(finished[0].completed.is_some());
    assert!(matches!(rig.client().job(id + 100), Err(Error::NotFound)));
}

#[test]
fn made_up_printers_of_each_sort_are_told_apart() {
    let sorts = [
        ("laser", Kind::Laser),
        ("inkjet", Kind::Inkjet),
        ("photo", Kind::Photo),
        ("all-in-one", Kind::AllInOne),
        ("large-format", Kind::LargeFormat),
        ("label", Kind::Label),
        ("pdf", Kind::File),
    ];
    let options: Vec<String> = sorts
        .iter()
        .flat_map(|(name, _)| {
            let kind = format!("{name}={name}");
            ["--printer".into(), name.to_string(), "--kind".into(), kind]
        })
        .chain(["--printer".into(), "raw".into()])
        .collect();
    let rig = Rig::start(&options.iter().map(String::as_str).collect::<Vec<_>>());
    let printers = rig.client().printers().unwrap();
    let read = |name: &str| printers.iter().find(|p| p.name == name).unwrap().kind;
    for (name, kind) in sorts {
        assert_eq!(read(name), kind, "{name}");
    }
    assert_eq!(read("raw"), Kind::Unknown);
}

#[test]
fn no_printers_is_an_empty_list() {
    let rig = Rig::start(&["--no-printers"]);
    assert!(rig.client().printers().unwrap().is_empty());
}

#[test]
fn hold_and_release() {
    let rig = Rig::start(&[]);
    let (_, rest) = busy_with(&rig, 1);
    let id = rest[0];
    let offered = job_controls(&rig.job(id), &printer(&rig));
    assert!(offered.hold && offered.delete && offered.reorder && !offered.release);

    rig.client().hold(id).unwrap();
    assert_eq!(rig.state(id), JobState::Held);
    rig.client().release(id).unwrap();
    assert_eq!(rig.state(id), JobState::Pending);
}

#[test]
fn delete_and_then_undo() {
    let rig = Rig::start(&[]);
    let (_, rest) = busy_with(&rig, 2);
    let (waiting, held) = (rest[0], rest[1]);
    let client = rig.client();
    client.hold(held).unwrap();

    for (id, before) in [(waiting, JobState::Pending), (held, JobState::Held)] {
        let deletion = client.delete(&rig.journal(), id).unwrap();
        assert!(!deletion.was_printing());
        assert_eq!(rig.state(id), JobState::Held);
        assert_eq!(rig.notes(), 1);
        deletion.undo(&client).unwrap();
        assert_eq!(rig.state(id), before);
        assert_eq!(rig.notes(), 0);
    }
}

#[test]
fn a_committed_deletion_cancels() {
    let rig = Rig::start(&[]);
    let (_, rest) = busy_with(&rig, 2);
    let client = rig.client();
    client.hold(rest[1]).unwrap();
    for &id in &rest {
        let deletion = client.delete(&rig.journal(), id).unwrap();
        deletion.commit(&client).unwrap();
        assert_eq!(rig.state(id), JobState::Canceled);
    }
    assert_eq!(rig.notes(), 0);
    let finished = client.jobs(Which::Finished).unwrap();
    assert_eq!(JobStatus::of(&finished[0], None), JobStatus::Deleted);
    assert!(matches!(
        client.delete(&rig.journal(), rest[0]),
        Err(Error::NotPossible)
    ));
    assert_eq!(rig.notes(), 0);
}

#[test]
fn deleting_the_printing_job_starts_the_next_and_undo_prints_it_again() {
    let rig = Rig::start(&[]);
    let (printing, rest) = busy_with(&rig, 1);
    let next = rest[0];
    let client = rig.client();

    let deletion = client.delete(&rig.journal(), printing).unwrap();
    assert!(deletion.was_printing());
    assert_eq!(rig.state(printing), JobState::Held);
    rig.wait_for_state(next, JobState::Processing);

    deletion.undo(&client).unwrap();
    assert_eq!(rig.state(printing), JobState::Pending);
    rig.device_busy(false);
    rig.wait_for_state(next, JobState::Completed);
    rig.wait_for_state(printing, JobState::Completed);
}

#[test]
fn a_crash_between_hold_and_cancel_does_not_leave_the_job_held() {
    let rig = Rig::start(&[]);
    let (_, rest) = busy_with(&rig, 1);
    let id = rest[0];
    let client = rig.client();

    let deletion = client.delete(&rig.journal(), id).unwrap();
    // While its owner lives, the deletion is nobody else's.
    assert!(rig.client().recover(&rig.journal()).unwrap().is_empty());
    assert!(matches!(
        client.delete(&rig.journal(), id),
        Err(Error::NotPossible)
    ));
    assert_eq!(rig.state(id), JobState::Held);

    // What a crash leaves: the note, no longer locked.
    drop(deletion);
    let done = rig.client().recover(&rig.journal()).unwrap();
    assert_eq!(done.len(), 1);
    assert!(matches!(done[0].result, Ok(true)));
    assert_eq!(rig.state(id), JobState::Canceled);
    assert_eq!(rig.notes(), 0);
}

#[test]
fn recovery_leaves_a_job_someone_released_and_other_servers_alone() {
    let rig = Rig::start(&[]);
    let (_, rest) = busy_with(&rig, 1);
    let id = rest[0];
    let client = rig.client();
    drop(client.delete(&rig.journal(), id).unwrap());

    let elsewhere =
        print_queue_core::Client::new(print_queue_core::Server::Socket(rig.path("none")));
    assert!(elsewhere.recover(&rig.journal()).unwrap().is_empty());
    assert_eq!(rig.notes(), 1);

    client.release(id).unwrap();
    let done = client.recover(&rig.journal()).unwrap();
    assert!(matches!(done[0].result, Ok(false)));
    assert_eq!(rig.state(id), JobState::Pending);
    assert_eq!(rig.notes(), 0);
}

#[test]
fn an_undo_that_could_not_be_sent_is_not_turned_into_a_deletion() {
    let rig = Rig::start(&[]);
    let (_, rest) = busy_with(&rig, 1);
    let id = rest[0];
    let client = rig.client();
    let deletion = client.delete(&rig.journal(), id).unwrap();

    rig.server_running(false);
    assert!(matches!(deletion.undo(&client), Err(Error::Unreachable(_))));
    assert!(matches!(
        client.recover(&rig.journal()).unwrap()[0].result,
        Err(Error::Unreachable(_))
    ));
    assert_eq!(rig.notes(), 1);

    rig.server_running(true);
    client.recover(&rig.journal()).unwrap();
    assert_ne!(rig.state(id), JobState::Held);
    assert_ne!(rig.state(id), JobState::Canceled);
    assert_eq!(rig.notes(), 0);
}

#[test]
fn moving_jobs_changes_what_cups_prints_next() {
    let rig = Rig::start(&[]);
    let (first, rest) = busy_with(&rig, 3);
    let [a, b, c] = rest[..] else { unreachable!() };
    let client = rig.client();
    let check = |order: [i32; 3]| {
        let expected = [first, order[0], order[1], order[2]];
        assert_eq!(rig.queue(), expected);
        assert_eq!(rig.waiting_by_cups(first), order);
    };
    check([a, b, c]);
    client.move_job(PRINTER, c, 0).unwrap();
    check([c, a, b]);
    // Down: the job itself keeps its priority.
    client.move_job(PRINTER, c, 2).unwrap();
    check([a, b, c]);
    assert_eq!(rig.job(c).priority, 51);
    // A job sent now still goes to the end.
    let late = rig.send("Late.pdf");
    assert_eq!(rig.queue().last(), Some(&late));
    client.move_job(PRINTER, b, 0).unwrap();
    client.cancel(first).unwrap();
    rig.wait_for_state(b, JobState::Processing);
}

#[test]
fn moving_past_priority_100_lowers_the_others() {
    let rig = Rig::start(&[]);
    let (first, rest) = busy_with(&rig, 2);
    let [a, b] = rest[..] else { unreachable!() };
    let client = rig.client();
    client.set_priority(a, 100).unwrap();
    client.move_job(PRINTER, b, 0).unwrap();
    assert_eq!(rig.waiting_by_cups(first), [b, a]);
    assert_eq!((rig.job(b).priority, rig.job(a).priority), (100, 99));
    client.move_job(PRINTER, a, 0).unwrap();
    assert_eq!(rig.waiting_by_cups(first), [a, b]);
}

#[test]
fn an_administrator_sees_and_controls_another_users_job() {
    let rig = Rig::start(&[]);
    busy_with(&rig, 0);
    let id = rig.send_as(Some("ines"), "Choir program.odt");
    let job = rig.job(id);
    assert_eq!((job.user.as_deref(), job.mine), (Some("ines"), false));
    assert_eq!(job_title(&job), "Choir program.odt");
    rig.client().hold(id).unwrap();
    assert_eq!(rig.state(id), JobState::Held);
}

#[test]
fn another_users_job_is_hidden_and_refused_without_rights() {
    let rig = Rig::start(&["--not-admin"]);
    busy_with(&rig, 0);
    let id = rig.send_as(Some("ines"), "Choir program.odt");
    let client = rig.client();
    let job = rig.job(id);
    assert_eq!(
        (job.title.as_deref(), job.user.as_deref(), job.mine),
        (None, None, false)
    );
    assert_eq!(job_title(&job), "Other job");

    assert!(matches!(client.hold(id), Err(Error::NotAllowed)));
    assert!(matches!(client.cancel(id), Err(Error::NotAllowed)));
    assert!(matches!(
        client.set_priority(id, 60),
        Err(Error::NotAllowed)
    ));
    assert!(matches!(
        client.delete(&rig.journal(), id),
        Err(Error::NotAllowed)
    ));
    assert_eq!(rig.notes(), 0);
    assert_eq!(rig.state(id), JobState::Pending);
    assert!(matches!(client.pause(PRINTER), Err(Error::NotAllowed)));
    assert_eq!(PrinterStatus::of(&printer(&rig)), PrinterStatus::Printing);

    // The other way round: under another name, a job of this user is out of reach.
    let mine = rig.send("Mine.pdf");
    assert!(matches!(
        rig.client_as("ines").hold(mine),
        Err(Error::NotAllowed)
    ));
}

#[test]
fn without_rights_a_move_past_another_users_job_is_all_or_nothing() {
    let rig = Rig::start(&["--not-admin"]);
    let (first, rest) = busy_with(&rig, 2);
    let [a, b] = rest[..] else { unreachable!() };
    let theirs = rig.send_as(Some("ines"), "Theirs.pdf");
    let client = rig.client();

    // Moving down raises b and then theirs, which is refused.
    assert!(matches!(
        client.move_job(PRINTER, a, 2),
        Err(Error::NotAllowed)
    ));
    assert_eq!(rig.waiting_by_cups(first), [a, b, theirs]);
    assert_eq!(rig.job(b).priority, 50);

    // Moving up past it touches only the user's own job.
    client.move_job(PRINTER, b, 0).unwrap();
    assert_eq!(rig.waiting_by_cups(first), [b, a, theirs]);
}

#[test]
fn pausing_a_printer_sends_its_job_back_to_the_start() {
    let rig = Rig::start(&[]);
    let (printing, _) = busy_with(&rig, 1);
    wait("the page to be counted", || {
        rig.job(printing).pages_done == 1
    });
    let client = rig.client();

    client.pause(PRINTER).unwrap();
    rig.wait_for_state(printing, JobState::Pending);
    let paused = printer(&rig);
    assert_eq!(PrinterStatus::of(&paused), PrinterStatus::Paused);
    assert!(printer_controls(&paused).resume);
    assert_eq!(
        JobStatus::of(&rig.job(printing), Some(&paused)),
        JobStatus::StartsOver
    );

    client.resume(PRINTER).unwrap();
    rig.wait_for_state(printing, JobState::Processing);
    assert_eq!(PrinterStatus::of(&printer(&rig)), PrinterStatus::Printing);
}

#[test]
fn print_again_when_the_file_is_kept() {
    let rig = Rig::start(&[]);
    rig.device_busy(false);
    let id = rig.send("Cards.pdf");
    rig.wait_for_state(id, JobState::Completed);
    assert!(job_controls(&rig.job(id), &printer(&rig)).print_again);
    rig.device_busy(true);
    rig.client().print_again(id).unwrap();
    rig.wait_for_state(id, JobState::Processing);
}

#[test]
fn no_print_again_when_files_are_not_kept() {
    let rig = Rig::start(&["--no-files"]);
    rig.device_busy(false);
    let id = rig.send("Cards.pdf");
    rig.wait_for_state(id, JobState::Completed);
    let job = rig.job(id);
    assert!(!job.file_kept);
    assert!(!job_controls(&job, &printer(&rig)).print_again);
    assert!(matches!(
        rig.client().print_again(id),
        Err(Error::NotPossible)
    ));
}

#[test]
fn a_jobs_file_reads_back_while_the_server_keeps_it() {
    let rig = Rig::start(&[]);
    let id = rig.send("a document");
    let client = rig.client();
    assert_eq!(client.document(id).unwrap(), b"%!PS\nshowpage\n");
    assert!(matches!(client.document(id + 1000), Err(Error::NotFound)));
}

#[test]
fn a_job_says_how_many_documents_it_has() {
    let rig = Rig::start(&[]);
    let (one, two) = (rig.send("a document"), rig.send_two_files());
    assert_eq!(rig.job(one).documents, 1);
    assert_eq!(rig.job(two).documents, 2);
    let listed = rig.client().jobs(print_queue_core::Which::Queue).unwrap();
    assert!(listed.iter().any(|j| j.id == two && j.documents == 2));
}

#[test]
fn another_users_file_and_a_discarded_one_are_refused() {
    let rig = Rig::start(&["--not-admin", "--no-files"]);
    rig.send("printing");
    let theirs = rig.send_as(Some("someone"), "theirs");
    assert!(matches!(
        rig.client().document(theirs),
        Err(Error::NotAllowed)
    ));
    let mine = rig.send("mine");
    rig.client().cancel(mine).unwrap();
    assert!(rig.client().document(mine).is_err());
}

#[test]
fn a_document_of_ones_own_is_printed_under_its_title() {
    let rig = Rig::start(&[]);
    let client = rig.client();
    client
        .print_pdf(PRINTER, "Test page", b"%PDF-1.4\n% made up\n")
        .unwrap();
    wait("the job", || !client.jobs(Which::Queue).unwrap().is_empty());
    let jobs = client.jobs(Which::Queue).unwrap();
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0].title.as_deref(), Some("Test page"));
    assert_eq!(jobs[0].printer, PRINTER);
    assert!(jobs[0].mine);
    assert_eq!(jobs[0].format.as_deref(), Some("application/pdf"));
    let id = jobs[0].id;
    assert_eq!(client.document(id).unwrap(), b"%PDF-1.4\n% made up\n");
    assert!(matches!(
        client.print_pdf("no-such-printer", "Test page", b"%PDF-1.4\n"),
        Err(Error::NotFound)
    ));
}

#[test]
fn a_file_is_fetched_only_of_the_job_that_was_meant() {
    let rig = Rig::start(&[]);
    let client = rig.client();
    rig.send("printing");
    let mine = rig.send("mine");
    let theirs = rig.send_as(Some("someone"), "theirs");
    let fetched = |id, created| client.document_of(id, created, 1024 * 1024);
    let created = rig.job(mine).created;
    assert_eq!(fetched(mine, created).unwrap(), b"%!PS\nshowpage\n");
    // A later job that got the same number was made at another time.
    let earlier = created.map(|c| c - 1);
    assert!(matches!(fetched(mine, earlier), Err(Error::NotFound)));
    // Another user's, which this user may fetch as an administrator of the server.
    let created = rig.job(theirs).created;
    assert!(matches!(fetched(theirs, created), Err(Error::NotFound)));
    // The server logs a request after answering it, in order: behind this one the log holds all.
    assert!(fetched(mine, rig.job(mine).created).is_ok());
    wait("the log", || rig.answered("CUPS-Get-Document") >= 2);
    assert_eq!(rig.answered("CUPS-Get-Document"), 2);
}

//! How many pages of a printing job are on paper.
//!
//! CUPS adds a page when a filter prepares it, so its number runs ahead of the printer. While
//! an own job is on a printer that speaks IPP, a thread asks that printer; [`trusted`] decides
//! what is shown.

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use ipp::model::DelimiterTag;

use crate::address::{self, Device, Target};
use crate::client::{Client, printer_uri};
use crate::model::{Job, JobState};
use crate::parse;
use crate::printer::{Failure, Question, Remote, Told, ask};
use crate::transport::Server;
use crate::watch::{Bus, Snapshot};
use crate::wire::{self, Request, code};

/// How long one question to a printer may take.
const LIMIT: Duration = Duration::from_secs(4);
/// Failures in a row after which a job's printer is left alone.
const FAILURES: u32 = 4;
/// Answers without any count after which the printer is taken not to have one.
const COUNTLESS: u32 = 3;
/// The longest pause between questions, in shortest pauses.
const SLOWEST: u32 = 2;

/// The one rule for the pages a job in the queue shows. A job on a printer shows what the
/// printer said, or nothing. For a job not on one, CUPS's number only tells whether it has been
/// printing before.
pub(crate) fn trusted(state: JobState, cups: u32, printer: Option<u32>) -> u32 {
    match state {
        JobState::Processing | JobState::Stopped => printer.unwrap_or(0),
        _ => cups,
    }
}

/// The job being looked for.
#[derive(Debug, Clone)]
struct Ours {
    id: i32,
    title: String,
    user: String,
    two_sided: bool,
}

impl Ours {
    /// CUPS's backend sends the job's title, or the job's number and title, and its user.
    fn is(&self, remote: &Remote) -> bool {
        let named = remote.name.as_deref().is_some_and(|name| {
            name == self.title || name == format!("{} - {}", self.id, self.title)
        });
        named && remote.user.as_deref() == Some(self.user.as_str())
    }

    /// This job among a printer's unfinished ones: the only one of its name that is printing,
    /// or else the only one of its name.
    fn among<'a>(&self, jobs: &'a [Remote]) -> Option<&'a Remote> {
        let mine: Vec<&Remote> = jobs.iter().filter(|r| r.id > 0 && self.is(r)).collect();
        let busy: Vec<&&Remote> = mine.iter().filter(|r| matches!(r.state, 5 | 6)).collect();
        match (busy.as_slice(), mine.as_slice()) {
            ([one], _) => Some(one),
            ([], [one]) => Some(one),
            _ => None,
        }
    }

    /// Page sides done by the printer's count: impressions, or else sheets.
    fn sides(&self, remote: &Remote) -> Option<u32> {
        let per_sheet = if remote.two_sided.unwrap_or(self.two_sided) {
            2
        } else {
            1
        };
        let by_sheets = remote.sheets.map(|s| s.saturating_mul(per_sheet));
        match remote.impressions {
            // Some printers count sheets and leave impressions at nothing.
            Some(0) => by_sheets.or(Some(0)),
            Some(n) => Some(n),
            None => by_sheets,
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Next {
    Wait(Duration),
    Stop(&'static str),
}

/// Asking one printer about one job.
struct Follow {
    target: Target,
    job: Ours,
    shortest: Duration,
    pause: Duration,
    checked: bool,
    remote: Option<i32>,
    /// The highest count the printer has given.
    count: Option<u32>,
    failures: u32,
    countless: u32,
}

impl Follow {
    fn new(target: Target, job: Ours, shortest: Duration) -> Follow {
        Follow {
            target,
            job,
            shortest,
            pause: shortest,
            checked: false,
            remote: None,
            count: None,
            failures: 0,
            countless: 0,
        }
    }

    /// Asks once.
    fn step(
        &mut self,
        ask: &mut dyn FnMut(&mut Target, Question) -> Result<Told, Failure>,
    ) -> Next {
        let question = match (self.checked, self.remote) {
            (false, _) => Question::Kind,
            (true, None) => Question::Jobs,
            (true, Some(id)) => Question::Job(id),
        };
        let told = match ask(&mut self.target, question) {
            Ok(told) => told,
            Err(Failure::SignIn) => return Next::Stop("the printer wants a sign-in"),
            Err(Failure::Gone) if self.remote.is_some() => {
                return Next::Stop("the printer no longer has the job");
            }
            Err(_) => {
                self.failures += 1;
                if self.failures >= FAILURES {
                    return Next::Stop("the printer does not answer");
                }
                return self.later();
            }
        };
        self.failures = 0;
        let jobs = match told {
            Told::Kind { print_server: true } => return Next::Stop("it is a print server"),
            Told::Kind {
                print_server: false,
            } => {
                self.checked = true;
                return Next::Wait(Duration::ZERO);
            }
            Told::Jobs(jobs) => jobs,
        };
        let found = match self.remote {
            Some(_) => jobs.first(),
            None => self.job.among(&jobs),
        };
        let Some(found) = found else {
            return self.later();
        };
        if self.remote.is_none() {
            self.remote = Some(found.id);
        }
        let Some(sides) = self.job.sides(found) else {
            self.countless += 1;
            if self.countless >= COUNTLESS {
                return Next::Stop("the printer gives no page count");
            }
            return self.later();
        };
        self.countless = 0;
        let before = self.count;
        self.count = Some(before.unwrap_or(0).max(sides));
        match found.state {
            // Canceled or aborted before a page: the backend may send the job again.
            7 | 8 if self.count == Some(0) => {
                self.remote = None;
                self.later()
            }
            7.. => Next::Stop("the printer is done with the job"),
            _ if before == self.count => self.later(),
            _ => {
                self.pause = self.shortest;
                Next::Wait(self.pause)
            }
        }
    }

    /// The next pause, longer than the last while nothing changes.
    fn later(&mut self) -> Next {
        let pause = self.pause;
        self.pause = (pause * 3 / 2).min(self.shortest * SLOWEST);
        Next::Wait(pause)
    }
}

/// Whether the print server is on this machine, so that its device addresses mean here what
/// they mean there.
fn is_here(server: &Server) -> bool {
    match server {
        Server::Socket(_) => true,
        Server::Tcp(host, _) => {
            host == "localhost" || host.parse().is_ok_and(|a: IpAddr| a.is_loopback())
        }
    }
}

/// The queue's device address, and the destination cups-browsed noted if it is one of its.
fn device_of(client: &Client, queue: &str) -> Option<(String, Option<String>)> {
    let mut request = Request::new(code::GET_PRINTER_ATTRIBUTES).ok()?;
    request
        .attribute("printer-uri", wire::uri(&printer_uri(queue)).ok()?)
        .ok()?;
    request.user(client.user()).ok()?;
    request
        .requested(&["device-uri", "cups-browsed-dest-printer-default"])
        .ok()?;
    let answer = client.send(request, "/").ok()?;
    let group = answer.groups(DelimiterTag::PrinterAttributes).next()?;
    Some((
        parse::string(group, "device-uri")?,
        parse::string(group, "cups-browsed-dest-printer-default"),
    ))
}

/// Where the printer of `job` can be asked, or why it cannot.
fn find(client: &Client, bus: &Bus, queue: &str, job: i32) -> Result<Target, &'static str> {
    if !is_here(client.server()) {
        return Err("the print server is another machine");
    }
    let (uri, noted) = device_of(client, queue).ok_or("the queue gives no device address")?;
    let mut device = address::device(&uri);
    if device == Some(Device::PerJob) {
        let destination = noted.as_deref().and_then(|n| address::chosen(n, job));
        device = destination.and_then(address::device);
    }
    let target = match device {
        Some(Device::At(target)) => target,
        Some(Device::Service { name, kind, domain }) => {
            address::resolve(bus, &name, &kind, &domain).ok_or("the printer was not found")?
        }
        Some(Device::PerJob) | None => return Err("the printer is not reached by IPP"),
    };
    if target.is_a_queue() {
        return Err("it is a print server");
    }
    Ok(target)
}

/// What a printer has said about a job.
#[derive(Debug, Clone, Copy, Default)]
struct Said {
    sides: Option<u32>,
    two_sided: Option<bool>,
}

struct Tracked {
    /// Dropping it ends the thread.
    _stop: Sender<()>,
    said: Arc<Mutex<Said>>,
}

/// Called with a line for the log: job numbers and reasons, never names or addresses.
pub(crate) type Note = Arc<dyn Fn(String) + Send + Sync>;

/// The page counts of the own jobs that are printing.
pub(crate) struct Counter {
    client: Client,
    bus: Bus,
    shortest: Duration,
    /// Says that a count changed.
    changed: Arc<dyn Fn() + Send + Sync>,
    note: Note,
    /// By job number and time of creation.
    jobs: HashMap<(i32, Option<i64>), Tracked>,
}

impl Counter {
    pub fn new(
        client: Client,
        bus: Bus,
        shortest: Duration,
        changed: Arc<dyn Fn() + Send + Sync>,
        note: Note,
    ) -> Counter {
        Counter {
            client,
            bus,
            shortest,
            changed,
            note,
            jobs: HashMap::new(),
        }
    }

    pub fn clear(&mut self) {
        self.jobs.clear();
    }

    /// Starts and ends the asking to fit what is printing, and puts the trusted counts into
    /// `snapshot`, which holds CUPS's.
    pub fn apply(&mut self, snapshot: &mut Snapshot) {
        let printing = |j: &Job| j.mine && j.state == JobState::Processing && j.title.is_some();
        let key = |j: &Job| (j.id, j.created);
        self.jobs
            .retain(|k, _| snapshot.jobs.iter().any(|j| key(j) == *k && printing(j)));
        for job in &mut snapshot.jobs {
            if printing(job) && !self.jobs.contains_key(&key(job)) {
                let tracked = self.track(job);
                self.jobs.insert(key(job), tracked);
            }
            let said = self.jobs.get(&key(job)).map_or_else(Said::default, |t| {
                *t.said.lock().unwrap_or_else(|e| e.into_inner())
            });
            job.pages_done = trusted(job.state, job.pages_done, said.sides);
            job.two_sided = said.two_sided.unwrap_or(job.two_sided);
        }
    }

    fn track(&self, job: &Job) -> Tracked {
        let (stop, stopped) = mpsc::channel::<()>();
        let said = Arc::new(Mutex::new(Said::default()));
        let told = said.clone();
        let (client, bus, shortest) = (self.client.clone(), self.bus.clone(), self.shortest);
        let (changed, note) = (self.changed.clone(), self.note.clone());
        let queue = job.printer.clone();
        let ours = Ours {
            id: job.id,
            title: job.title.clone().unwrap_or_default(),
            user: job.user.clone().unwrap_or_default(),
            two_sided: job.two_sided,
        };
        thread::spawn(move || {
            let id = ours.id;
            let without = |why| note(format!("job {id}: no page count: {why}"));
            let target = match find(&client, &bus, &queue, id) {
                Ok(target) => target,
                Err(why) => return without(why),
            };
            let user = ours.user.clone();
            let mut follow = Follow::new(target, ours, shortest);
            let mut ask = |target: &mut Target, question| ask(target, &user, question, LIMIT);
            let mut counted = false;
            loop {
                // Nothing is sent for a job that is no longer followed.
                if !matches!(stopped.try_recv(), Err(mpsc::TryRecvError::Empty)) {
                    return;
                }
                let next = follow.step(&mut ask);
                let new = {
                    let mut said = told.lock().unwrap_or_else(|e| e.into_inner());
                    let new = said.sides != follow.count;
                    said.sides = follow.count;
                    new
                };
                if new {
                    if !counted {
                        counted = true;
                        note(format!("job {id}: pages counted by the printer"));
                    }
                    changed();
                }
                match next {
                    Next::Wait(pause) => {
                        if stopped.recv_timeout(pause) != Err(RecvTimeoutError::Timeout) {
                            return;
                        }
                    }
                    Next::Stop(why) if counted => {
                        return note(format!("job {id}: no more asking: {why}"));
                    }
                    Next::Stop(why) => return without(why),
                }
            }
        });
        Tracked { _stop: stop, said }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHORTEST: Duration = Duration::from_secs(2);

    fn ours() -> Ours {
        Ours {
            id: 7,
            title: "Map.pdf".into(),
            user: "ada".into(),
            two_sided: false,
        }
    }

    fn remote(id: i32, name: &str, user: &str, state: i32, impressions: Option<u32>) -> Remote {
        Remote {
            id,
            name: Some(name.into()),
            user: Some(user.into()),
            state,
            impressions,
            ..Default::default()
        }
    }

    fn follow(checked: bool) -> Follow {
        let target = Target {
            tls: false,
            host: "printer".into(),
            port: 631,
            resource: "/ipp/print".into(),
        };
        let mut follow = Follow::new(target, ours(), SHORTEST);
        follow.checked = checked;
        follow
    }

    /// One step against a printer that answers `told`; the question asked and what follows.
    fn step(follow: &mut Follow, told: Result<Told, Failure>) -> (Question, Next) {
        let mut asked = None;
        let next = follow.step(&mut |_, question| {
            asked = Some(question);
            told.clone()
        });
        (asked.unwrap(), next)
    }

    fn one(state: i32, impressions: u32) -> Result<Told, Failure> {
        Ok(Told::Jobs(vec![remote(
            40,
            "Map.pdf",
            "ada",
            state,
            Some(impressions),
        )]))
    }

    fn secs(n: u64) -> Next {
        Next::Wait(Duration::from_secs(n))
    }

    #[test]
    fn a_job_on_a_printer_shows_only_what_the_printer_said() {
        assert_eq!(trusted(JobState::Processing, 4, Some(2)), 2);
        assert_eq!(trusted(JobState::Processing, 4, None), 0);
        assert_eq!(trusted(JobState::Stopped, 4, None), 0);
        assert_eq!(trusted(JobState::Stopped, 4, Some(1)), 1);
        // Waiting after a pause: the number says that it starts over.
        assert_eq!(trusted(JobState::Pending, 4, None), 4);
        assert_eq!(trusted(JobState::Held, 0, None), 0);
    }

    #[test]
    fn our_job_is_known_by_name_and_user() {
        let ours = ours();
        let id = |jobs: &[Remote]| ours.among(jobs).map(|r| r.id);
        assert_eq!(id(&[remote(1, "Map.pdf", "ada", 5, None)]), Some(1));
        assert_eq!(id(&[remote(1, "7 - Map.pdf", "ada", 5, None)]), Some(1));
        for other in [
            remote(1, "Map.pdf", "bob", 5, None),
            remote(1, "Menu.pdf", "ada", 5, None),
            remote(1, "8 - Map.pdf", "ada", 5, None),
            remote(0, "Map.pdf", "ada", 5, None),
            Remote {
                id: 1,
                state: 5,
                ..Default::default()
            },
        ] {
            assert_eq!(id(&[other]), None);
        }
        // Printed twice: the one on the printer, and no guess when that does not tell.
        let both = |a, b| {
            [
                remote(1, "Map.pdf", "ada", a, None),
                remote(2, "Map.pdf", "ada", b, None),
            ]
        };
        assert_eq!(id(&both(3, 5)), Some(2));
        assert_eq!(id(&both(5, 5)), None);
        assert_eq!(id(&both(3, 3)), None);
    }

    #[test]
    fn sides_from_impressions_or_else_sheets() {
        let sides = |two_sided, said, impressions, sheets| {
            let ours = Ours {
                two_sided,
                ..ours()
            };
            ours.sides(&Remote {
                two_sided: said,
                impressions,
                sheets,
                ..Default::default()
            })
        };
        assert_eq!(sides(false, None, Some(3), Some(2)), Some(3));
        assert_eq!(sides(false, None, None, Some(2)), Some(2));
        assert_eq!(sides(true, None, None, Some(2)), Some(4));
        assert_eq!(sides(false, Some(true), None, Some(2)), Some(4));
        assert_eq!(sides(true, Some(false), None, Some(2)), Some(2));
        assert_eq!(sides(false, None, Some(0), Some(2)), Some(2));
        assert_eq!(sides(false, None, Some(0), None), Some(0));
        assert_eq!(sides(false, None, None, None), None);
    }

    #[test]
    fn the_printer_is_checked_then_searched_then_followed_by_number() {
        let mut f = follow(false);
        let (asked, next) = step(
            &mut f,
            Ok(Told::Kind {
                print_server: false,
            }),
        );
        assert_eq!((asked, next), (Question::Kind, Next::Wait(Duration::ZERO)));
        let (asked, next) = step(&mut f, one(5, 1));
        assert_eq!((asked, next), (Question::Jobs, secs(2)));
        let (asked, _) = step(&mut f, one(5, 2));
        assert_eq!((asked, f.count), (Question::Job(40), Some(2)));
        // It never goes back.
        step(&mut f, one(5, 1));
        assert_eq!(f.count, Some(2));
        let (_, next) = step(&mut f, one(9, 4));
        assert_eq!(
            (next, f.count),
            (Next::Stop("the printer is done with the job"), Some(4))
        );
    }

    #[test]
    fn questions_slow_down_while_nothing_changes() {
        let mut f = follow(true);
        assert_eq!(step(&mut f, one(5, 1)).1, secs(2));
        let waits: Vec<Next> = (0..6).map(|_| step(&mut f, one(5, 1)).1).collect();
        let ms = |n| Next::Wait(Duration::from_millis(n));
        assert_eq!(
            waits,
            [ms(2000), ms(3000), ms(4000), ms(4000), ms(4000), ms(4000)]
        );
        assert_eq!(step(&mut f, one(5, 2)).1, secs(2));
    }

    #[test]
    fn a_printer_that_fails_is_given_up() {
        let mut f = follow(true);
        for _ in 0..3 {
            assert!(matches!(
                step(&mut f, Err(Failure::NoAnswer)).1,
                Next::Wait(_)
            ));
        }
        // An answer starts the run of failures afresh.
        step(&mut f, one(5, 1));
        for _ in 0..3 {
            assert!(matches!(
                step(&mut f, Err(Failure::NoAnswer)).1,
                Next::Wait(_)
            ));
        }
        assert_eq!(
            step(&mut f, Err(Failure::NoAnswer)).1,
            Next::Stop("the printer does not answer")
        );
        assert_eq!(
            step(&mut follow(false), Err(Failure::SignIn)).1,
            Next::Stop("the printer wants a sign-in")
        );
        assert_eq!(
            step(&mut follow(false), Ok(Told::Kind { print_server: true })).1,
            Next::Stop("it is a print server")
        );
    }

    #[test]
    fn a_printer_without_counts_is_given_up() {
        let mut f = follow(true);
        let none = Ok(Told::Jobs(vec![remote(40, "Map.pdf", "ada", 5, None)]));
        step(&mut f, none.clone());
        step(&mut f, none.clone());
        assert_eq!(
            step(&mut f, none).1,
            Next::Stop("the printer gives no page count")
        );
        assert_eq!(f.count, None);
    }

    #[test]
    fn a_job_sent_again_is_looked_for_again() {
        let mut f = follow(true);
        step(&mut f, one(5, 0));
        step(&mut f, one(8, 0));
        assert_eq!(step(&mut f, one(5, 1)).0, Question::Jobs);
    }

    #[test]
    fn a_print_server_on_another_machine_names_other_devices() {
        let tcp = |host: &str| is_here(&Server::Tcp(host.into(), 631));
        assert!(tcp("localhost") && tcp("127.0.0.1") && tcp("::1"));
        assert!(!tcp("printbox") && !tcp("10.0.0.2"));
        assert!(is_here(&Server::Socket("/x/cups.sock".into())));
    }
}

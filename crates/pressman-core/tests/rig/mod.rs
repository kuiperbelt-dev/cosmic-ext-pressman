//! A private CUPS server for one test, from tools/cups-rig.sh. Nothing here can reach the
//! system's: every program gets `CUPS_SERVER` set to the rig's socket, and the script's guard
//! accepts that socket before anything is sent.

#![allow(dead_code)]

use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant};

use pressman_core::{Client, Job, JobState, Journal, Server, Which};
use tempfile::TempDir;

/// The rig's script, from this package or from the one at the repository's root.
fn script() -> PathBuf {
    let here = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let found = here
        .ancestors()
        .map(|folder| folder.join("tools/cups-rig.sh"))
        .find(|path| path.exists());
    found.expect("tools/cups-rig.sh")
}

pub const PRINTER: &str = "front-room";

pub struct Rig {
    folder: TempDir,
    socket: PathBuf,
}

fn run(command: &mut Command) -> String {
    let out = command
        .output()
        .unwrap_or_else(|e| panic!("{command:?}: {e}"));
    assert!(
        out.status.success(),
        "{command:?}: {}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

impl Rig {
    /// A rig whose device keeps every job on the printer until [`Rig::device_busy`] says not to.
    pub fn start(options: &[&str]) -> Rig {
        // AppArmor lets cupsd write under /tmp and not much else.
        let folder = tempfile::Builder::new()
            .prefix("pq-rig-")
            .tempdir_in("/tmp")
            .unwrap();
        let socket = folder.path().join("cups.sock");
        let rig = Rig { folder, socket };
        run(Command::new(script())
            .arg("start")
            .arg(rig.folder.path())
            .args(["--parent", &std::process::id().to_string()])
            .args(options));
        run(rig.program(script()).arg("guard"));
        std::fs::write(rig.path("document"), "%!PS\nshowpage\n").unwrap();
        rig.device_busy(true);
        rig
    }

    /// Adds a printer reached by IPP, made up by tools/made-up-printer.py with `options`.
    pub fn ipp_printer(&self, name: &str, options: &[&str]) {
        run(Command::new(script())
            .arg("ipp")
            .arg(self.folder.path())
            .arg(name)
            .args(options));
    }

    /// Starts a made-up IPP printer without a queue and returns its address.
    pub fn device(&self, name: &str, options: &[&str]) -> String {
        let mut command = Command::new(script());
        command.arg("device").arg(self.folder.path()).arg(name);
        run(command.args(options)).trim().to_owned()
    }

    /// Prints a made-up PDF of `pages` pages on `printer` and returns the job number.
    pub fn send_pages(&self, printer: &str, title: &str, pages: u32) -> i32 {
        let file = self.path("pages.pdf");
        run(Command::new("python3")
            .arg("-I")
            .arg(script().with_file_name("make-document.py"))
            .arg(&file)
            .args([&pages.to_string(), "text", "0"]));
        let mut lp = self.program("lp");
        lp.env("LC_ALL", "C").arg("-h").arg(&self.socket);
        let said = run(lp.args(["-d", printer, "-t", title]).arg(file));
        let id = said
            .split_whitespace()
            .nth(3)
            .and_then(|w| w.rsplit('-').next());
        id.and_then(|n| n.parse().ok())
            .unwrap_or_else(|| panic!("unexpected: {said}"))
    }

    /// Runs `lpadmin` against the rig.
    pub fn lpadmin(&self, args: &[&str]) {
        let mut lpadmin = self.program("/usr/sbin/lpadmin");
        run(lpadmin.arg("-h").arg(&self.socket).args(args));
    }

    pub fn path(&self, name: &str) -> PathBuf {
        self.folder.path().join(name)
    }

    fn program(&self, name: impl AsRef<std::ffi::OsStr>) -> Command {
        let mut command = Command::new(name);
        command.env("CUPS_SERVER", &self.socket);
        // `lp` reads the user's options from here, never from the real home.
        command.env("HOME", self.folder.path());
        command
    }

    /// The private D-Bus of a rig started with `--bus`.
    pub fn bus(&self) -> String {
        format!("unix:path={}", self.path("bus").display())
    }

    /// How often the server has answered `operation`.
    pub fn answered(&self, operation: &str) -> usize {
        let log = std::fs::read_to_string(self.path("log/access_log")).unwrap_or_default();
        let ok = format!(" {operation} successful-ok");
        log.lines().filter(|l| l.ends_with(&ok)).count()
    }

    pub fn server(&self) -> Server {
        Server::Socket(self.socket.clone())
    }

    pub fn client(&self) -> Client {
        Client::new(self.server())
    }

    pub fn client_as(&self, user: &str) -> Client {
        Client::acting_as(self.server(), user)
    }

    pub fn journal(&self) -> Journal {
        Journal::new(self.path("journal"))
    }

    pub fn notes(&self) -> usize {
        std::fs::read_dir(self.path("journal")).map_or(0, |d| d.count())
    }

    pub fn device_busy(&self, busy: bool) {
        if busy {
            std::fs::write(self.path("device-busy"), "").unwrap();
        } else {
            std::fs::remove_file(self.path("device-busy")).unwrap();
        }
    }

    pub fn server_running(&self, running: bool) {
        let action = if running { "start" } else { "stop" };
        run(Command::new(script())
            .arg("server")
            .arg(self.folder.path())
            .arg(action));
    }

    /// Prints a made-up document and returns the job number.
    pub fn send(&self, title: &str) -> i32 {
        self.send_as(None, title)
    }

    pub fn send_as(&self, user: Option<&str>, title: &str) -> i32 {
        let mut lp = self.program("lp");
        lp.env("LC_ALL", "C")
            .arg("-h")
            .arg(&self.socket)
            .args(["-d", PRINTER, "-t", title]);
        if let Some(user) = user {
            lp.args(["-U", user]);
        }
        // "request id is front-room-3 (1 file(s))"
        let said = run(lp.arg(self.path("document")));
        let id = said
            .split_whitespace()
            .nth(3)
            .and_then(|w| w.rsplit('-').next());
        id.and_then(|n| n.parse().ok())
            .unwrap_or_else(|| panic!("unexpected: {said}"))
    }

    /// The job numbers in the order CUPS itself lists them, without `printing`: CUPS lists
    /// the job on the printer by its priority like any other.
    pub fn waiting_by_cups(&self, printing: i32) -> Vec<i32> {
        let mut lpstat = self.program("lpstat");
        let said = run(lpstat
            .env("LC_ALL", "C")
            .arg("-h")
            .arg(&self.socket)
            .arg("-o"));
        // "front-room-3   user   1024   date"
        said.lines()
            .filter_map(|l| {
                l.split_whitespace()
                    .next()?
                    .rsplit('-')
                    .next()?
                    .parse()
                    .ok()
            })
            .filter(|&id| id != printing)
            .collect()
    }

    pub fn job(&self, id: i32) -> Job {
        self.client().job(id).unwrap()
    }

    pub fn state(&self, id: i32) -> JobState {
        self.job(id).state
    }

    pub fn wait_for_state(&self, id: i32, state: JobState) {
        wait(&format!("job {id} to be {state:?}"), || {
            self.state(id) == state
        });
    }

    pub fn queue(&self) -> Vec<i32> {
        self.client()
            .jobs(Which::Queue)
            .unwrap()
            .iter()
            .map(|j| j.id)
            .collect()
    }
}

impl Drop for Rig {
    fn drop(&mut self) {
        let _ = Command::new(script())
            .arg("stop")
            .arg(self.folder.path())
            .status();
    }
}

pub fn wait(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while !done() {
        assert!(Instant::now() < deadline, "gave up waiting for {what}");
        std::thread::sleep(Duration::from_millis(30));
    }
}

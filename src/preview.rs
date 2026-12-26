//! A picture of a document's first page and its number of pages, read from the file the print
//! server keeps. The file is untrusted:
//!
//! - A PDF is read by poppler's `pdfinfo` and `pdftoppm`, each in a bubblewrap sandbox that
//!   sees the system's programs and fonts and nothing else (no home, no network, nothing to
//!   write to), with limits on processor time and memory, and killed after [`PATIENCE`].
//!   Without the sandbox there is no picture.
//! - A PNG or JPEG picture is decoded here, with limits on its size and on the memory used.
//! - Anything else gets none.

use std::io::{Cursor, Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Sender};
use std::thread;
use std::time::{Duration, Instant};

use print_queue_core::Client;
use rustix::process::{Pid, Signal, kill_process_group};

use crate::clock;

/// The longer side of a picture, in pixels.
const SIDE: u32 = 280;
/// The longest a program may take over a file.
const PATIENCE: Duration = Duration::from_secs(10);
const CPU_SECONDS: u32 = 8;
const MEMORY: u64 = 512 * 1024 * 1024;
/// Output above this is refused.
const MAX_OUTPUT: u64 = 16 * 1024 * 1024;
/// A printed picture with a longer side than this is not decoded.
const MAX_PICTURE: u32 = 12_000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// What could be learned about a file.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Preview {
    pub pages: Option<u32>,
    pub picture: Option<Picture>,
}

/// The line of `pdfinfo` that counts the pages.
fn page_count(info: &str) -> Option<u32> {
    let line = info.lines().find_map(|l| l.strip_prefix("Pages:"))?;
    line.trim().parse().ok().filter(|&n| n > 0)
}

/// A command for `program` in the sandbox.
fn sandboxed(program: &str, args: &[&str]) -> Command {
    let mut command = Command::new("setsid");
    command.args([
        "bwrap",
        "--unshare-all",
        "--die-with-parent",
        "--clearenv",
        "--ro-bind",
        "/usr",
        "/usr",
        "--symlink",
        "usr/bin",
        "/bin",
        "--symlink",
        "usr/lib",
        "/lib",
        "--symlink",
        "usr/lib64",
        "/lib64",
        "--ro-bind-try",
        "/etc/fonts",
        "/etc/fonts",
        "--ro-bind-try",
        "/etc/ld.so.cache",
        "/etc/ld.so.cache",
        "--ro-bind-try",
        "/var/cache/fontconfig",
        "/var/cache/fontconfig",
        "--proc",
        "/proc",
        "--dev",
        "/dev",
        "--remount-ro",
        "/",
        "--",
        "prlimit",
    ]);
    command
        .arg(format!("--cpu={CPU_SECONDS}"))
        .arg(format!("--as={MEMORY}"))
        .args(["--fsize=0", "--core=0", "--", "nice", program])
        .args(args);
    command
}

/// What `command` writes when given `input`, if it ends well and in time.
fn run(mut command: Command, input: &[u8], patience: Duration) -> Option<Vec<u8>> {
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let (mut stdin, stdout) = (child.stdin.take()?, child.stdout.take()?);
    let output = thread::scope(|scope| {
        // The program may stop reading early, which ends the writing with an error.
        scope.spawn(move || stdin.write_all(input));
        let output = scope.spawn(move || {
            let mut all = Vec::new();
            stdout.take(MAX_OUTPUT).read_to_end(&mut all).map(|_| all)
        });
        let until = Instant::now() + patience;
        let ended = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status.success(),
                Ok(None) if Instant::now() < until => thread::sleep(Duration::from_millis(10)),
                _ => {
                    // `setsid` makes a group of its own of the sandbox and all that runs in it.
                    // Killing bwrap alone leaves a program running when it is still starting.
                    let _ = child.kill();
                    if let Some(group) = Pid::from_raw(child.id() as i32) {
                        let _ = kill_process_group(group, Signal::KILL);
                    }
                    let _ = child.wait();
                    break false;
                }
            }
        };
        let output = output.join().ok()?.ok()?;
        ended.then_some(output)
    });
    output.filter(|o| (o.len() as u64) < MAX_OUTPUT)
}

/// A picture no longer than [`SIDE`], from PNG or JPEG.
fn picture(bytes: &[u8]) -> Option<Picture> {
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_PICTURE);
    limits.max_image_height = Some(MAX_PICTURE);
    limits.max_alloc = Some(MEMORY);
    let mut reader = image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    reader.limits(limits);
    let small = reader.decode().ok()?.thumbnail(SIDE, SIDE).into_rgba8();
    Some(Picture {
        width: small.width(),
        height: small.height(),
        rgba: small.into_raw(),
    })
}

fn pdf(bytes: &[u8]) -> Preview {
    let info = run(sandboxed("pdfinfo", &["-"]), bytes, PATIENCE);
    let side = SIDE.to_string();
    let args = [
        "-png",
        "-f",
        "1",
        "-l",
        "1",
        "-singlefile",
        "-scale-to",
        &side,
        "-",
    ];
    let page = run(sandboxed("pdftoppm", &args), bytes, PATIENCE);
    Preview {
        pages: info.and_then(|i| page_count(&String::from_utf8_lossy(&i))),
        picture: page.and_then(|p| picture(&p)),
    }
}

/// Reads a file by what its first bytes say it is, not by what it was declared to be.
pub fn preview(bytes: &[u8]) -> Preview {
    if bytes.starts_with(b"%PDF-") {
        pdf(bytes)
    } else if bytes.starts_with(b"\x89PNG\r\n") || bytes.starts_with(b"\xff\xd8\xff") {
        match picture(bytes) {
            Some(picture) => Preview {
                pages: Some(1),
                picture: Some(picture),
            },
            None => Preview::default(),
        }
    } else {
        Preview::default()
    }
}

/// Tells one job's file from that of a later job with the same number.
pub type Key = (i32, Option<i64>);

/// Reads files one at a time on a thread of its own.
#[derive(Clone)]
pub struct Previewer(Sender<Key>);

impl Previewer {
    /// `reply` is called on the previewer's thread, once for each job asked about.
    pub fn start(client: Client, reply: impl Fn(Key, Preview) + Send + 'static) -> Previewer {
        let (send, receive) = mpsc::channel::<Key>();
        thread::spawn(move || {
            for key in receive {
                let found = match client.document_of(key.0, key.1, print_queue_core::MAX_BODY) {
                    Ok(bytes) => preview(&bytes),
                    Err(e) => {
                        say!("{} no file of job {}: {e}", clock(), key.0);
                        Preview::default()
                    }
                };
                reply(key, found);
            }
        });
        Previewer(send)
    }

    pub fn ask(&self, key: Key) {
        // Fails only once the thread is gone.
        let _ = self.0.send(key);
    }
}

/// Whether this computer has what the sandbox needs.
pub fn sandbox_works() -> bool {
    Path::new("/usr").exists() && run(sandboxed("true", &[]), b"", PATIENCE).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A made-up PDF of `pages` pages.
    fn document(pages: u32) -> Vec<u8> {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("made.pdf");
        let script = concat!(env!("CARGO_MANIFEST_DIR"), "/tools/make-document.py");
        let made = Command::new("python3")
            .args(["-I", script])
            .arg(&file)
            .arg(pages.to_string())
            .status()
            .unwrap();
        assert!(made.success());
        std::fs::read(file).unwrap()
    }

    #[test]
    fn a_pdf_gives_its_pages_and_a_picture_of_the_first() {
        assert!(sandbox_works(), "bwrap cannot make a sandbox here");
        let found = preview(&document(12));
        assert_eq!(found.pages, Some(12));
        let picture = found.picture.expect("a picture");
        // A letter page, standing.
        assert_eq!((picture.height, picture.width), (280, 217));
        assert_eq!(picture.rgba.len(), 280 * 217 * 4);
    }

    #[test]
    fn what_cannot_be_read_gives_nothing() {
        assert_eq!(preview(b"%!PS\nshowpage\n"), Preview::default());
        assert_eq!(preview(b"%PDF-1.4\nnot really"), Preview::default());
        assert_eq!(preview(b"\x89PNG\r\nnot really"), Preview::default());
        assert_eq!(preview(b""), Preview::default());
    }

    #[test]
    fn a_printed_picture_is_one_page() {
        let mut png = Vec::new();
        image::RgbaImage::new(1000, 500)
            .write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        let found = preview(&png);
        assert_eq!(found.pages, Some(1));
        let picture = found.picture.unwrap();
        assert_eq!((picture.width, picture.height), (280, 140));
    }

    #[test]
    fn a_picture_too_large_is_not_decoded() {
        let mut png = Vec::new();
        image::GrayImage::new(MAX_PICTURE + 1, 1)
            .write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        assert_eq!(preview(&png), Preview::default());
    }

    #[test]
    fn the_sandbox_sees_no_files_of_ours() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("ours");
        std::fs::write(&file, "private").unwrap();
        let path = file.to_str().unwrap();
        assert_eq!(
            run(sandboxed("cat", &["/usr/bin/true"]), b"", PATIENCE).map(|o| !o.is_empty()),
            Some(true)
        );
        assert_eq!(run(sandboxed("cat", &[path]), b"", PATIENCE), None);
        let home = concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml");
        assert_eq!(run(sandboxed("cat", &[home]), b"", PATIENCE), None);
    }

    #[test]
    fn a_program_that_takes_too_long_is_killed() {
        let start = Instant::now();
        let out = run(sandboxed("sleep", &["30"]), b"", Duration::from_millis(300));
        assert_eq!(out, None);
        assert!(start.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn a_program_killed_while_its_sandbox_starts_leaves_nothing_running() {
        for wait in 0..60 {
            let start = Instant::now();
            let patience = Duration::from_micros(wait * 500);
            assert_eq!(run(sandboxed("sleep", &["20"]), b"", patience), None);
            assert!(
                start.elapsed() < Duration::from_secs(10),
                "stopped after {patience:?}"
            );
        }
    }

    #[test]
    fn the_page_line() {
        assert_eq!(page_count("Title: x\nPages:          12\n"), Some(12));
        assert_eq!(page_count("Pages: 0\n"), None);
        assert_eq!(page_count("Title: Pages: 3\n"), None);
    }
}

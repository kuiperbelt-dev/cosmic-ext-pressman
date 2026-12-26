//! Looking at a job's document: when that is offered, what may be handed to another program, and
//! the private copy that program reads.
//!
//! Copies live under the runtime folder, which only this user can read and which ends with the
//! session:
//!
//! - A previewed copy goes when the preview closes or the app ends.
//! - An opened copy is used again when the same job is opened again, and stays after the app ends, because the program that opened it may read it
//!   again. A later start removes it once it is [`OPENED_FOR`] old.

use std::fs::{self, DirBuilder, File, OpenOptions, Permissions};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime};

use print_queue_core::Job;

use crate::fl;
use crate::preview::Key;

/// The largest answer taken from the server for one document.
pub const LIMIT: u64 = 200 * 1024 * 1024;
/// How long an opened copy is left alone.
pub const OPENED_FOR: Duration = Duration::from_secs(60 * 60);
/// The longest name of a copy, in bytes, without its extension.
const NAME: usize = 120;

/// The ending of a copy that is still being written.
const PART: &str = "part";

/// Whether looking at the job's document is offered. Only the user's own: an administrator of
/// the server can read anyone's. `finished` jobs need their file to have been kept.
pub fn offered(job: &Job, finished: bool) -> bool {
    job.mine && (!finished || job.file_kept)
}

/// Why a document is not shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    SeveralFiles,
    Kind,
    TooLarge,
    Gone,
    NotAllowed,
    Server,
    /// No program took the file.
    NoProgram,
    /// The copy could not be written.
    NoCopy,
    /// The copy would take more than half of what is free.
    NoRoom,
}

impl Refusal {
    pub fn words(self) -> String {
        match self {
            Refusal::SeveralFiles => fl!("document-several"),
            Refusal::Kind => fl!("document-kind"),
            Refusal::TooLarge => fl!("document-too-large"),
            Refusal::Gone => fl!("document-gone"),
            Refusal::NotAllowed => fl!("error-not-allowed"),
            Refusal::Server => fl!("error-server"),
            Refusal::NoProgram => fl!("document-no-program"),
            Refusal::NoCopy => fl!("document-no-copy"),
            Refusal::NoRoom => fl!("document-no-room"),
        }
    }
}

/// What can be told from the job alone.
pub fn check(job: &Job) -> Result<(), Refusal> {
    if job.documents > 1 {
        return Err(Refusal::SeveralFiles);
    }
    // Raw files are whatever the printer understands, and PostScript is a program.
    if matches!(
        job.format.as_deref(),
        Some("application/vnd.cups-raw" | "application/postscript")
    ) {
        return Err(Refusal::Kind);
    }
    if job.size_bytes.is_some_and(|size| size > LIMIT) {
        return Err(Refusal::TooLarge);
    }
    Ok(())
}

/// The kinds of file handed to another program.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Pdf,
    Png,
    Jpeg,
    Gif,
    Tiff,
    Text,
}

impl Kind {
    /// What the first bytes say, whatever the job declares. `None` for anything not listed.
    pub fn of(bytes: &[u8]) -> Option<Kind> {
        let starts = |magic: &[u8]| bytes.starts_with(magic);
        if starts(b"%PDF-") {
            Some(Kind::Pdf)
        } else if starts(b"\x89PNG\r\n\x1a\n") {
            Some(Kind::Png)
        } else if starts(b"\xff\xd8\xff") {
            Some(Kind::Jpeg)
        } else if starts(b"GIF87a") || starts(b"GIF89a") {
            Some(Kind::Gif)
        } else if starts(b"II*\0") || starts(b"MM\0*") {
            Some(Kind::Tiff)
        } else if is_text(bytes) {
            Some(Kind::Text)
        } else {
            None
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            Kind::Pdf => "pdf",
            Kind::Png => "png",
            Kind::Jpeg => "jpg",
            Kind::Gif => "gif",
            Kind::Tiff => "tif",
            Kind::Text => "txt",
        }
    }
}

/// UTF-8 without control characters other than those of lines and pages, and neither a script
/// nor PostScript.
fn is_text(bytes: &[u8]) -> bool {
    !bytes.is_empty()
        && !bytes.starts_with(b"#!")
        && !bytes.starts_with(b"%!")
        && std::str::from_utf8(bytes).is_ok_and(|text| {
            text.chars()
                .all(|c| !c.is_control() || matches!(c, '\t' | '\n' | '\r' | '\x0c'))
        })
}

/// A harmless file name from a job's title. The extension is the detected kind's.
pub fn file_name(title: &str, kind: Kind) -> String {
    let extension = kind.extension();
    // Also the marks that turn the direction of the letters around them.
    let hidden = |c: char| {
        c.is_control()
            || matches!(c, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
    };
    let clean: String = title
        .chars()
        .filter(|&c| !hidden(c))
        .map(|c| if c == '/' || c == '\\' { '-' } else { c })
        .collect();
    let mut name = clean.trim_start_matches(['.', ' ', '-']).trim_end();
    if let Some((stem, end)) = name.rsplit_once('.')
        && end.eq_ignore_ascii_case(extension)
    {
        name = stem;
    }
    let mut end = name.len().min(NAME);
    while !name.is_char_boundary(end) {
        end -= 1;
    }
    let name = name[..end].trim_end();
    let name = if name.is_empty() { "Document" } else { name };
    format!("{name}.{extension}")
}

/// What a copy is for, which says how long it is kept.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Use {
    Preview,
    Open,
}

impl Use {
    fn folder(self) -> &'static str {
        match self {
            Use::Preview => "preview",
            Use::Open => "open",
        }
    }
}

/// The folder of copies. Each copy has a folder of its own, named for the process that made it,
/// so that the program showing it finds no neighbors to step to.
#[derive(Debug)]
pub struct Store {
    root: PathBuf,
    made: AtomicU64,
    /// The bytes free in the file system a path is on.
    free: fn(&Path) -> io::Result<u64>,
}

fn free(path: &Path) -> io::Result<u64> {
    let stat = rustix::fs::statvfs(path)?;
    Ok(stat.f_bavail.saturating_mul(stat.f_frsize))
}

/// What tells the copy of one job from another's: its server, number and time of creation.
pub fn mark(server: &str, (id, created): Key) -> String {
    let mut hasher = DefaultHasher::new();
    server.hash(&mut hasher);
    let created = created.map_or("unknown".into(), |c| c.to_string());
    format!("{id}_{created}_{:016x}", hasher.finish())
}

fn private_folder(path: &Path) -> io::Result<()> {
    DirBuilder::new().recursive(true).mode(0o700).create(path)?;
    fs::set_permissions(path, Permissions::from_mode(0o700))
}

/// The number of the process that made the copy in `folder`.
fn maker(folder: &Path) -> Option<u32> {
    folder
        .file_name()?
        .to_str()?
        .split_once('-')?
        .0
        .parse()
        .ok()
}

impl Store {
    pub fn new(runtime: &Path) -> Store {
        Store {
            root: runtime.join("cosmic-ext-print-queue"),
            made: AtomicU64::new(0),
            free,
        }
    }

    /// The opened copy of the job `mark` stands for, if one is there. Its hour starts anew.
    pub fn opened(&self, mark: &str) -> Option<PathBuf> {
        let end = format!("-{mark}");
        let ours = |folder: &PathBuf| {
            let name = folder.file_name().and_then(|n| n.to_str());
            name.is_some_and(|n| n.ends_with(&end))
        };
        let whole = |file: &PathBuf| file.extension().is_some_and(|e| e != PART);
        let (folder, path) = self.copies(Use::Open).filter(ours).find_map(|folder| {
            let mut files = fs::read_dir(&folder).ok()?.flatten().map(|e| e.path());
            let path = files.find(whole)?;
            Some((folder, path))
        })?;
        // Without this a start could remove it just as a program is given it.
        let _ = File::open(folder).and_then(|f| f.set_modified(SystemTime::now()));
        Some(path)
    }

    /// Writes a copy that takes at most half of what is free: the runtime folder is memory
    /// that other programs need too. Refused with [`io::ErrorKind::StorageFull`] otherwise.
    pub fn write(&self, what: Use, mark: &str, name: &str, bytes: &[u8]) -> io::Result<PathBuf> {
        let kind = self.root.join(what.folder());
        private_folder(&self.root)?;
        private_folder(&kind)?;
        if bytes.len() as u64 > (self.free)(&kind)? / 2 {
            return Err(io::ErrorKind::StorageFull.into());
        }
        let number = self.made.fetch_add(1, Ordering::Relaxed);
        let folder = kind.join(format!("{}-{number}-{mark}", std::process::id()));
        private_folder(&folder)?;
        let path = folder.join(name);
        // Under another name until it is whole, so that a copy cut off is never taken up again.
        let part = folder.join(format!("{name}.{PART}"));
        let written = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&part)
            .and_then(|mut file| file.write_all(bytes))
            .and_then(|()| fs::rename(&part, &path));
        if let Err(e) = written {
            self.remove(&path);
            return Err(e);
        }
        Ok(path)
    }

    /// Removes the copy at `path` with its folder.
    pub fn remove(&self, path: &Path) {
        if let Some(folder) = path.parent().filter(|f| f.starts_with(&self.root)) {
            let _ = fs::remove_dir_all(folder);
        }
    }

    fn copies(&self, what: Use) -> impl Iterator<Item = PathBuf> {
        let entries = fs::read_dir(self.root.join(what.folder()));
        entries.into_iter().flatten().flatten().map(|e| e.path())
    }

    /// Removes this process's previewed copies.
    pub fn end(&self) {
        for folder in self.copies(Use::Preview) {
            if maker(&folder) == Some(std::process::id()) {
                let _ = fs::remove_dir_all(folder);
            }
        }
    }

    /// Removes what processes that have ended left behind; `alive` says which still run.
    pub fn sweep(&self, now: SystemTime, alive: impl Fn(u32) -> bool) {
        for what in [Use::Preview, Use::Open] {
            for folder in self.copies(what) {
                let running = maker(&folder).is_some_and(&alive);
                let recent = what == Use::Open
                    && fs::metadata(&folder)
                        .and_then(|m| m.modified())
                        .is_ok_and(|at| now.duration_since(at).is_ok_and(|age| age < OPENED_FOR));
                if !running && !recent {
                    let _ = fs::remove_dir_all(folder);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job() -> Job {
        Job {
            mine: true,
            documents: 1,
            format: Some("application/pdf".into()),
            ..Default::default()
        }
    }

    #[test]
    fn offered_for_ones_own_and_when_finished_only_with_the_file() {
        let mut job = job();
        assert!(offered(&job, false));
        assert!(!offered(&job, true));
        job.file_kept = true;
        assert!(offered(&job, true));
        job.mine = false;
        assert!(!offered(&job, false));
        assert!(!offered(&job, true));
    }

    #[test]
    fn several_files_raw_postscript_and_the_too_large_are_refused() {
        assert_eq!(check(&job()), Ok(()));
        let with = |change: fn(&mut Job)| {
            let mut job = job();
            change(&mut job);
            check(&job)
        };
        assert_eq!(with(|j| j.documents = 2), Err(Refusal::SeveralFiles));
        assert_eq!(
            with(|j| j.format = Some("application/vnd.cups-raw".into())),
            Err(Refusal::Kind)
        );
        assert_eq!(
            with(|j| j.format = Some("application/postscript".into())),
            Err(Refusal::Kind)
        );
        assert_eq!(with(|j| j.size_bytes = Some(200 * 1024 * 1024)), Ok(()));
        assert_eq!(
            with(|j| j.size_bytes = Some(200 * 1024 * 1024 + 1)),
            Err(Refusal::TooLarge)
        );
    }

    #[test]
    fn only_the_listed_kinds_are_known() {
        let known: [(&[u8], Kind); 7] = [
            (b"%PDF-1.7\n", Kind::Pdf),
            (b"\x89PNG\r\n\x1a\nrest", Kind::Png),
            (b"\xff\xd8\xff\xe0", Kind::Jpeg),
            (b"GIF89a", Kind::Gif),
            (b"II*\0rest", Kind::Tiff),
            (b"MM\0*rest", Kind::Tiff),
            ("Caf\u{e9}\r\n\ttwo\x0c".as_bytes(), Kind::Text),
        ];
        for (bytes, kind) in known {
            assert_eq!(Kind::of(bytes), Some(kind), "{bytes:?}");
        }
        let unknown: [&[u8]; 8] = [
            b"",
            b"%!PS\nshowpage\n",
            b"#!/bin/sh\necho\n",
            b"\x7fELF\x02\x01\x01\0",
            b"PK\x03\x04\x14\0",
            b"\x1bE\x1b&l0O text for a printer",
            b"\x1b%-12345X@PJL\n",
            b"\xfe\xfe not text",
        ];
        for bytes in unknown {
            assert_eq!(Kind::of(bytes), None, "{bytes:?}");
        }
    }

    #[test]
    fn a_name_is_made_harmless() {
        let pdf = |title| file_name(title, Kind::Pdf);
        assert_eq!(pdf("Kite pattern.pdf"), "Kite pattern.pdf");
        assert_eq!(pdf("Kite pattern.PDF"), "Kite pattern.pdf");
        assert_eq!(pdf("run me.sh"), "run me.sh.pdf");
        assert_eq!(pdf("../../etc/passwd"), "etc-passwd.pdf");
        assert_eq!(pdf("..hidden"), "hidden.pdf");
        assert_eq!(pdf("-rf"), "rf.pdf");
        assert_eq!(pdf("a\nb\0c\u{202e}fdp.exe"), "abcfdp.exe.pdf");
        assert_eq!(pdf(" . "), "Document.pdf");
        assert_eq!(pdf(""), "Document.pdf");
        let long = "\u{e9}".repeat(200);
        assert_eq!(pdf(&long), format!("{}.pdf", "\u{e9}".repeat(60)));
    }

    fn mode(path: &Path) -> u32 {
        fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    #[test]
    fn a_copy_is_private_and_goes_with_its_folder() {
        let runtime = tempfile::tempdir().unwrap();
        let store = Store::new(runtime.path());
        let one = store.write(Use::Preview, "1", "a.pdf", b"one").unwrap();
        let two = store.write(Use::Preview, "1", "a.pdf", b"two").unwrap();
        assert_eq!(fs::read(&one).unwrap(), b"one");
        assert_eq!(fs::read(&two).unwrap(), b"two");
        assert_eq!(mode(&one), 0o600);
        for folder in one.ancestors().skip(1).take(3) {
            assert_eq!(mode(folder), 0o700, "{folder:?}");
        }
        store.remove(&one);
        assert!(!one.parent().unwrap().exists());
        assert!(two.exists());
    }

    #[test]
    fn the_end_removes_previewed_copies_and_keeps_opened_ones() {
        let runtime = tempfile::tempdir().unwrap();
        let store = Store::new(runtime.path());
        let previewed = store.write(Use::Preview, "1", "a.pdf", b"one").unwrap();
        let opened = store.write(Use::Open, "1", "b.pdf", b"two").unwrap();
        store.end();
        assert!(!previewed.exists());
        assert!(opened.exists());
    }

    #[test]
    fn a_start_removes_what_ended_processes_left() {
        let runtime = tempfile::tempdir().unwrap();
        let store = Store::new(runtime.path());
        let previewed = store.write(Use::Preview, "1", "a.pdf", b"one").unwrap();
        let opened = store.write(Use::Open, "1", "b.pdf", b"two").unwrap();
        let now = SystemTime::now();
        // Its maker runs: nothing goes, however old.
        store.sweep(now + OPENED_FOR * 2, |_| true);
        assert!(previewed.exists() && opened.exists());
        store.sweep(now, |_| false);
        assert!(!previewed.exists());
        assert!(opened.exists());
        store.sweep(now + OPENED_FOR + Duration::from_secs(60), |_| false);
        assert!(!opened.exists());
    }

    #[test]
    fn a_mark_is_the_same_for_the_same_job_only() {
        let one = mark("/run/a.sock", (4, Some(1_800_000_000)));
        assert_eq!(one, mark("/run/a.sock", (4, Some(1_800_000_000))));
        for other in [
            mark("printbox:631", (4, Some(1_800_000_000))),
            mark("/run/a.sock", (5, Some(1_800_000_000))),
            mark("/run/a.sock", (4, Some(1_800_000_001))),
            mark("/run/a.sock", (4, None)),
        ] {
            assert_ne!(one, other);
        }
        assert!(!one.contains(['-', '/']), "{one}");
    }

    #[test]
    fn an_opened_copy_is_found_again_also_by_a_later_run() {
        let runtime = tempfile::tempdir().unwrap();
        let store = Store::new(runtime.path());
        assert_eq!(store.opened("a"), None);
        let copy = store.write(Use::Open, "a", "b.pdf", b"two").unwrap();
        store.write(Use::Preview, "c", "c.pdf", b"one").unwrap();
        assert_eq!(store.opened("a"), Some(copy.clone()));
        assert_eq!(Store::new(runtime.path()).opened("a"), Some(copy));
        assert_eq!(store.opened("b"), None);
        // A previewed copy goes with the preview, so it is not one to open.
        assert_eq!(store.opened("c"), None);
    }

    #[test]
    fn a_copy_cut_off_while_written_is_not_found() {
        let runtime = tempfile::tempdir().unwrap();
        let store = Store::new(runtime.path());
        let copy = store.write(Use::Open, "a", "b.pdf", b"two").unwrap();
        fs::rename(&copy, copy.with_extension("pdf.part")).unwrap();
        assert_eq!(store.opened("a"), None);
    }

    #[test]
    fn a_copy_found_again_is_left_alone_for_another_hour() {
        let runtime = tempfile::tempdir().unwrap();
        let store = Store::new(runtime.path());
        let copy = store.write(Use::Open, "a", "b.pdf", b"two").unwrap();
        let now = SystemTime::now();
        let folder = fs::File::open(copy.parent().unwrap()).unwrap();
        folder.set_modified(now - OPENED_FOR * 2).unwrap();
        assert_eq!(store.opened("a"), Some(copy.clone()));
        store.sweep(now + Duration::from_secs(60), |_| false);
        assert!(copy.exists());
    }

    #[test]
    fn a_copy_takes_at_most_half_of_what_is_free() {
        let runtime = tempfile::tempdir().unwrap();
        let mut store = Store::new(runtime.path());
        store.free = |_| Ok(10);
        for what in [Use::Preview, Use::Open] {
            store.write(what, "a", "a.pdf", b"12345").unwrap();
            let refused = store.write(what, "b", "a.pdf", b"123456").unwrap_err();
            assert_eq!(refused.kind(), io::ErrorKind::StorageFull);
        }
        assert_eq!(store.opened("b"), None);
    }
}

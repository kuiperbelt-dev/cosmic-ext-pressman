//! The write side of the worker: one task per book runs the save, delete, read and refresh requests in
//! order, driving the pure steps of `steps.rs` with real calls.
//!
//! The tasks belong to the worker, not to one connection, so a save that is under way when EDS restarts
//! carries on: it waits for the book to open again and reads the card back. Calls have no short time
//! limit (`Config::write_timeout`); events keep flowing while they wait, because this is a separate task.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use async_channel::{Receiver, Sender};
use async_executor::LocalExecutor;
use async_io::Timer;

use crate::Config;
use crate::bus::{CardWrite, Failure, call, get_property, write_call};
use crate::log::Log;
use crate::steps::{
    Action, DeleteJob, DeleteOutcome, Input, Matcher, RefreshWatch, Refreshed, SaveJob,
    SaveOutcome, is_clean, is_rejected, is_transient,
};
use crate::vcard::{card_uid, with_bookkeeping};
use crate::worker::{Link, Shared, list_sources};

const BOOK_IFACE: &str = "org.gnome.evolution.dataserver.AddressBook";
/// How long to wait for the end of a refresh while the book is offline.
const SIGNAL_GRACE: Duration = Duration::from_millis(1500);
/// How long after the empty `Progress` a late `Error` signal can still arrive.
const ERROR_GRACE: Duration = Duration::from_millis(200);
const POLL: Duration = Duration::from_millis(100);

/// The answer of a request that was cut short because the worker stopped.
pub(crate) trait Interrupted {
    fn interrupted() -> Self;
}

impl Interrupted for SaveOutcome {
    fn interrupted() -> Self {
        SaveOutcome::Interrupted
    }
}
impl Interrupted for DeleteOutcome {
    fn interrupted() -> Self {
        DeleteOutcome::Interrupted
    }
}
impl Interrupted for TakenBack {
    fn interrupted() -> Self {
        TakenBack::Interrupted
    }
}
impl Interrupted for Result<Option<String>, String> {
    fn interrupted() -> Self {
        Err("interrupted".into())
    }
}
impl Interrupted for Refreshed {
    fn interrupted() -> Self {
        Refreshed {
            clean: false,
            online: false,
            rejected: false,
        }
    }
}

/// The sending end of an answer. If it is dropped unanswered, the receiver is told the work was
/// interrupted, so a request never vanishes without a word.
pub(crate) struct Reply<T: Interrupted>(Option<Sender<T>>);

impl<T: Interrupted> Reply<T> {
    pub(crate) fn new() -> (Reply<T>, Receiver<T>) {
        let (tx, rx) = async_channel::bounded(1);
        (Reply(Some(tx)), rx)
    }

    pub(crate) fn send(mut self, value: T) {
        if let Some(tx) = self.0.take() {
            let _ = tx.try_send(value);
        }
    }
}

impl<T: Interrupted> Drop for Reply<T> {
    fn drop(&mut self) {
        if let Some(tx) = self.0.take() {
            let _ = tx.try_send(T::interrupted());
        }
    }
}

pub(crate) struct SaveReq {
    pub(crate) book: String,
    pub(crate) uid: String,
    pub(crate) original: Option<String>,
    pub(crate) edited: String,
    pub(crate) matcher: Matcher,
    /// Read back only; nothing is written.
    pub(crate) verify: bool,
    pub(crate) reply: Reply<SaveOutcome>,
}

/// What one import wrote, to be taken back.
#[derive(Clone)]
pub struct TakeBack {
    pub book: String,
    /// The cards the import added, as EDS saved them.
    pub added: Vec<String>,
    pub replaced: Vec<Replaced>,
    /// Whether the card as saved (first argument) and as it is now (second) say the same.
    pub same: Matcher,
    /// Whether a card written back is there.
    pub matcher: Matcher,
}

/// A card the import wrote over.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Replaced {
    /// What the import wrote, as EDS saved it.
    pub written: String,
    /// What was there before, with its picture inside.
    pub old: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Tally {
    pub removed: usize,
    /// Replaced cards that hold what they held before.
    pub restored: usize,
    /// Added cards that are not there.
    pub gone: usize,
    /// Cards changed since the import, which are left as they are.
    pub kept: usize,
    pub failed: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TakenBack {
    Done(Tally),
    /// The book's server cannot be reached; nothing was touched.
    Offline,
    Failed {
        reason: String,
    },
    Interrupted,
}

pub(crate) enum WriteReq {
    Read {
        book: String,
        uid: String,
        reply: Reply<Result<Option<String>, String>>,
    },
    Save(SaveReq),
    Delete {
        book: String,
        uid: String,
        seen: String,
        reply: Reply<DeleteOutcome>,
    },
    TakeBack {
        what: TakeBack,
        reply: Reply<TakenBack>,
    },
    Refresh {
        book: String,
        reply: Reply<Refreshed>,
    },
}

impl WriteReq {
    fn book(&self) -> &str {
        match self {
            WriteReq::Read { book, .. }
            | WriteReq::Delete { book, .. }
            | WriteReq::Refresh { book, .. } => book,
            WriteReq::TakeBack { what, .. } => &what.book,
            WriteReq::Save(s) => &s.book,
        }
    }

    /// Answers without doing anything: nothing was sent.
    fn fail(self, reason: &str) {
        let reason = reason.to_string();
        match self {
            WriteReq::Read { reply, .. } => reply.send(Err(reason)),
            // Nothing was sent, and a verify has not learned anything: the book is only closed for now.
            WriteReq::Save(s) if s.verify => s.reply.send(SaveOutcome::Unknown { reason }),
            WriteReq::Save(s) => s.reply.send(SaveOutcome::NotSaved { reason }),
            WriteReq::Delete { reply, .. } => reply.send(DeleteOutcome::Failed { reason }),
            WriteReq::TakeBack { reply, .. } => reply.send(TakenBack::Failed { reason }),
            WriteReq::Refresh { reply, .. } => reply.send(Refreshed {
                clean: false,
                online: false,
                rejected: false,
            }),
        }
    }
}

#[derive(Clone)]
struct Env {
    cfg: Rc<Config>,
    log: Log,
    shared: Rc<RefCell<Shared>>,
}

/// Hands a request to its book's writer, starting the writer the first time.
pub(crate) fn dispatch(
    ex: &LocalExecutor<'static>,
    cfg: &Rc<Config>,
    log: &Log,
    shared: &Rc<RefCell<Shared>>,
    req: WriteReq,
) {
    let book = req.book().to_string();
    if !shared.borrow().books.contains_key(&book) {
        req.fail("no-such-book");
        return;
    }
    let tx = {
        let mut sh = shared.borrow_mut();
        sh.writers
            .entry(book.clone())
            .or_insert_with(|| {
                let (tx, rx) = async_channel::unbounded();
                let env = Env {
                    cfg: cfg.clone(),
                    log: log.clone(),
                    shared: shared.clone(),
                };
                ex.spawn(writer_loop(env, rx)).detach();
                tx
            })
            .clone()
    };
    if let Err(e) = tx.try_send(req) {
        e.into_inner().fail("worker-stopped");
    }
}

async fn writer_loop(env: Env, rx: Receiver<WriteReq>) {
    while let Ok(req) = rx.recv().await {
        env.run(req).await;
    }
}

/// EDS's "no such contact" error: `E_BOOK_CLIENT_ERROR_CONTACT_NOT_FOUND`, code 1 of the book client
/// quark, which D-Bus carries as an unmapped GError name.
fn not_found(code: &str) -> bool {
    code.ends_with("e_2dbook_2dclient_2derror_2dquark.Code1")
}

impl Env {
    fn link(&self, book: &str) -> Option<(zbus::Connection, Link)> {
        let sh = self.shared.borrow();
        let conn = sh.conn.clone()?;
        let link = sh.books.get(book)?.link.clone()?;
        Some((conn, link))
    }

    async fn run(&self, req: WriteReq) {
        if self.link(req.book()).is_none() {
            req.fail("book-unavailable");
            return;
        }
        let started = Instant::now();
        match req {
            WriteReq::Read { book, uid, reply } => {
                reply.send(self.read_card(&book, &uid).await);
            }
            WriteReq::Refresh { book, reply } => {
                reply.send(self.refresh(&book).await);
            }
            WriteReq::Save(s) => {
                let remote = self.link(&s.book).is_some_and(|(_, l)| l.remote);
                let (mut job, first) = if s.verify {
                    SaveJob::verify(s.original, s.edited, s.uid.clone(), remote, s.matcher)
                } else {
                    SaveJob::start(s.original, s.edited, s.uid.clone(), remote, s.matcher)
                };
                let out = self
                    .drive(
                        &s.book,
                        &s.uid,
                        first,
                        |i| job.step(i),
                        || SaveOutcome::Unknown {
                            reason: "matcher-panicked".into(),
                        },
                    )
                    .await;
                let line = format!(
                    "save finished outcome={} ms={}",
                    save_word(&out),
                    started.elapsed().as_millis()
                );
                if matches!(
                    out,
                    SaveOutcome::NotSaved { .. } | SaveOutcome::RefusedByServer { .. }
                ) {
                    self.log.error("save-failed", &line);
                } else {
                    self.log.debug("saved", &line);
                }
                s.reply.send(out);
            }
            WriteReq::Delete {
                book,
                uid,
                seen,
                reply,
            } => {
                let remote = self.link(&book).is_some_and(|(_, l)| l.remote);
                let (mut job, first) = DeleteJob::start(seen, uid.clone(), remote);
                let out = self
                    .drive(
                        &book,
                        &uid,
                        first,
                        |i| job.step(i),
                        || DeleteOutcome::Failed {
                            reason: "panicked".into(),
                        },
                    )
                    .await;
                let ok = matches!(out, DeleteOutcome::Deleted | DeleteOutcome::AlreadyGone);
                let line = format!(
                    "delete finished ok={ok} ms={}",
                    started.elapsed().as_millis()
                );
                if ok {
                    self.log.debug("deleted", &line);
                } else {
                    self.log.error("delete-failed", &line);
                }
                reply.send(out);
            }
            WriteReq::TakeBack { what, reply } => {
                let out = self.take_back(&what).await;
                let line = format!(
                    "take back of {} finished {out:?} ms={}",
                    what.added.len() + what.replaced.len(),
                    started.elapsed().as_millis()
                );
                if matches!(out, TakenBack::Failed { .. }) {
                    self.log.error("take-back-failed", &line);
                } else {
                    self.log.debug("taken-back", &line);
                }
                reply.send(out);
            }
        }
    }

    /// Takes back what one import wrote. Only a card that still says what the import left is touched, and each is
    /// read back. A book that cannot reach its server is left alone.
    async fn take_back(&self, t: &TakeBack) -> TakenBack {
        let book = t.book.as_str();
        let failed = |reason: String| TakenBack::Failed { reason };
        let remote = self.link(book).is_some_and(|(_, l)| l.remote);
        if remote {
            let r = self.refresh(book).await;
            if !r.online {
                return TakenBack::Offline;
            }
            if !r.clean {
                return failed("not-synced".into());
            }
        }
        let mut tally = Tally::default();
        let mut remove = Vec::new();
        for saved in &t.added {
            let Some(uid) = card_uid(saved) else {
                return failed("no-uid".into());
            };
            match self.read_card(book, &uid).await {
                Ok(None) => tally.gone += 1,
                Ok(Some(now)) if (t.same)(saved, &now) => remove.push(uid),
                Ok(Some(_)) => tally.kept += 1,
                Err(reason) => return failed(reason),
            }
        }
        if !remove.is_empty() {
            let uids: Vec<&str> = remove.iter().map(String::as_str).collect();
            // The reply is not used: what is left says what happened.
            let _ = self.write(book, CardWrite::RemoveAll(&uids)).await;
            for uid in &remove {
                match self.read_card(book, uid).await {
                    Ok(None) => tally.removed += 1,
                    Ok(Some(_)) => tally.failed += 1,
                    Err(reason) => return failed(reason),
                }
            }
        }
        for r in &t.replaced {
            let Some(uid) = card_uid(&r.written) else {
                return failed("no-uid".into());
            };
            let now = match self.read_card(book, &uid).await {
                Ok(Some(now)) => now,
                Ok(None) => {
                    tally.gone += 1;
                    continue;
                }
                Err(reason) => return failed(reason),
            };
            if (t.same)(&r.written, &now) {
                let edited = with_bookkeeping(&now, &r.old);
                let (mut job, first) =
                    SaveJob::start(Some(now), edited, uid.clone(), remote, t.matcher.clone());
                let out = self
                    .drive(
                        book,
                        &uid,
                        first,
                        |i| job.step(i),
                        || SaveOutcome::Unknown {
                            reason: "matcher-panicked".into(),
                        },
                    )
                    .await;
                match out {
                    SaveOutcome::Saved { .. } => tally.restored += 1,
                    _ => tally.failed += 1,
                }
            } else if (t.same)(&r.old, &now) {
                tally.restored += 1;
            } else {
                tally.kept += 1;
            }
        }
        // A book that went offline in between only queued the changes.
        if remote && !self.online(book).await {
            return failed("went-offline".into());
        }
        TakenBack::Done(tally)
    }

    /// Makes the calls a job asks for until it finishes.
    async fn drive<O>(
        &self,
        book: &str,
        uid: &str,
        mut action: Action<O>,
        mut step: impl FnMut(Input) -> Action<O>,
        panicked: impl Fn() -> O,
    ) -> O {
        loop {
            let input = match action {
                Action::Done(o) => return o,
                Action::Read => Input::Card(self.read_card(book, uid).await),
                Action::Create(c) => Input::Replied(self.write(book, CardWrite::Create(&c)).await),
                Action::Modify(c) => Input::Replied(self.write(book, CardWrite::Modify(&c)).await),
                Action::Remove(u) => Input::Replied(self.write(book, CardWrite::Remove(&u)).await),
                Action::Refresh => Input::Refreshed(self.refresh(book).await),
                Action::Online => Input::Online(self.online(book).await),
            };
            // The caller's matcher runs inside `step`; a panic in it must not end the worker.
            action = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| step(input))) {
                Ok(next) => next,
                Err(_) => return panicked(),
            };
        }
    }

    async fn write(&self, book: &str, w: CardWrite<'_>) -> Result<(), String> {
        let Some((conn, link)) = self.link(book) else {
            return Err("book-unavailable".into());
        };
        let kind = match w {
            CardWrite::Create(_) => "create",
            CardWrite::Modify(_) => "modify",
            CardWrite::Remove(_) | CardWrite::RemoveAll(_) => "remove",
        };
        let t = Instant::now();
        let r = write_call(&conn, &link.name, &link.path, w, self.cfg.write_timeout).await;
        let code = r.as_ref().err().map(Failure::code);
        let line = format!(
            "{kind} call ms={} code={}",
            t.elapsed().as_millis(),
            code.as_deref().unwrap_or("ok")
        );
        self.log.debug("call", &line);
        r.map_err(|f| f.code())
    }

    /// Reads one card. A missing card is `Ok(None)`. While EDS is away or the book is reopening this
    /// waits, up to the write timeout.
    async fn read_card(&self, book: &str, uid: &str) -> Result<Option<String>, String> {
        let deadline = Instant::now() + self.cfg.write_timeout;
        loop {
            let failure = match self.link(book) {
                None => "book-unavailable".to_string(),
                Some((conn, link)) => {
                    match call(
                        &conn,
                        &link.name,
                        &link.path,
                        BOOK_IFACE,
                        "GetContact",
                        &(uid,),
                        self.cfg.call_timeout,
                    )
                    .await
                    {
                        Ok(r) => match r.body().deserialize::<String>() {
                            Ok(card) => return Ok(Some(card)),
                            Err(_) => return Err("decode".into()),
                        },
                        Err(f) => f.code(),
                    }
                }
            };
            if not_found(&failure) {
                return Ok(None);
            }
            let waiting = failure == "book-unavailable" || is_transient(&failure);
            if !waiting || Instant::now() >= deadline {
                let line = format!("read failed code={failure}");
                self.log.warning("read-failed", &line);
                return Err(failure);
            }
            Timer::after(POLL * 2).await;
        }
    }

    /// Asks the book to sync and applies the design's clean refresh rule to what it saw.
    async fn refresh(&self, book: &str) -> Refreshed {
        let Some((conn, link)) = self.link(book) else {
            return Refreshed {
                clean: false,
                online: false,
                rejected: false,
            };
        };
        if let Some(e) = self.shared.borrow_mut().books.get_mut(book) {
            e.watch = RefreshWatch::default();
        }
        let t = Instant::now();
        let r = call(
            &conn,
            &link.name,
            &link.path,
            BOOK_IFACE,
            "Refresh",
            &(),
            self.cfg.write_timeout,
        )
        .await;
        let returned = r.is_ok();
        // `Refresh` returns when the sync is scheduled. The sync ends with an empty `Progress`, which a slow
        // server sends long after; while the book is offline nothing is coming, so the wait is short.
        while returned && !self.watch(book).progress_empty {
            let limit = if self.is_online(book) {
                self.cfg.write_timeout
            } else {
                SIGNAL_GRACE
            };
            if t.elapsed() >= limit {
                break;
            }
            Timer::after(POLL / 4).await;
        }
        // EDS sends `Error` just after the empty `Progress`.
        if returned && self.watch(book).progress_empty {
            Timer::after(ERROR_GRACE).await;
        }
        let online = self.online(book).await;
        let connection = self.connection_status(&conn, book).await;
        let watch = self.watch(book);
        let clean = is_clean(returned, watch, online, &connection);
        let rejected = is_rejected(returned, watch, online, &connection);
        let line = format!(
            "refresh finished ms={} returned={returned} progress_empty={} errors={} rejections={} online={online} connection={connection} clean={clean} rejected={rejected}",
            t.elapsed().as_millis(),
            watch.progress_empty,
            watch.errors,
            watch.rejections
        );
        self.log.debug("refreshed", &line);
        Refreshed {
            clean,
            online,
            rejected,
        }
    }

    /// The book's `Online` property, read fresh.
    async fn online(&self, book: &str) -> bool {
        let Some((conn, link)) = self.link(book) else {
            return false;
        };
        get_property::<bool>(
            &conn,
            &link.name,
            &link.path,
            BOOK_IFACE,
            "Online",
            self.cfg.call_timeout,
        )
        .await
        .unwrap_or(false)
    }

    fn is_online(&self, book: &str) -> bool {
        self.shared
            .borrow()
            .books
            .get(book)
            .is_some_and(|e| e.online)
    }

    fn watch(&self, book: &str) -> RefreshWatch {
        self.shared
            .borrow()
            .books
            .get(book)
            .map(|e| e.watch)
            .unwrap_or_default()
    }

    /// The source's `ConnectionStatus`, read fresh from the registry.
    async fn connection_status(&self, conn: &zbus::Connection, book: &str) -> String {
        let name = self.shared.borrow().sources_name.clone();
        match list_sources(conn, &name, self.cfg.call_timeout).await {
            Ok(raws) => raws
                .into_iter()
                .find(|s| s.uid == book)
                .map(|s| s.status)
                .unwrap_or_default(),
            Err(_) => String::new(),
        }
    }
}

fn save_word(o: &SaveOutcome) -> &'static str {
    match o {
        SaveOutcome::Saved { .. } => "saved",
        SaveOutcome::WaitingToSync { .. } => "waiting",
        SaveOutcome::RefusedByServer { .. } => "refused",
        SaveOutcome::ReplacedByNewer { .. } => "replaced",
        SaveOutcome::DeletedElsewhere => "deleted",
        SaveOutcome::NotSaved { .. } => "not-saved",
        SaveOutcome::DraftOnly { .. } => "draft-only",
        SaveOutcome::Changed { .. } => "changed",
        SaveOutcome::Unknown { .. } => "unknown",
        SaveOutcome::Interrupted => "interrupted",
    }
}

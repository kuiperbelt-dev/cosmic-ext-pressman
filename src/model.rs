//! What the window knows and shows, apart from how it looks.

use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use pressman_core::words::JobStatus;
use pressman_core::{Job, JobState, Printer, Snapshot, job_controls, op};

use crate::worker::Act;

/// A line of the list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    /// As last seen.
    pub job: Job,
    /// The job has left the queue, and its row stays while the pointer is over the list.
    pub gone: bool,
}

/// Where to move jobs in the queue.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Move {
    /// First of those waiting.
    Next,
    Up,
    Down,
    /// Before this waiting job, or after the last one.
    Before(Option<i32>),
}

/// Which jobs of the printer are listed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tab {
    #[default]
    Queue,
    Finished,
    /// The printer's setup, with no jobs.
    Setup,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Link {
    #[default]
    Connecting,
    Up,
    Lost,
}

/// A job deleted while Undo is still on offer.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Deleted {
    id: i32,
    title: String,
    printing: bool,
}

/// What a deletion's toast says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Notice {
    /// One waiting job.
    Deleted(String),
    /// The job that was printing: taking it back prints it from the start.
    Stopped(String),
    Several(usize),
    /// Jobs sent to the printer of this name; one is named by its title.
    Moved {
        title: Option<String>,
        count: usize,
        to: String,
    },
}

/// Jobs sent to another printer, while Undo is on offer.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Moved {
    ids: Vec<i32>,
    /// The queue they came from.
    from: String,
    title: Option<String>,
    /// The name of the printer they went to.
    to: String,
}

#[derive(Debug, Default)]
pub struct Model {
    pub link: Link,
    pub printers: Vec<Printer>,
    /// The jobs of all printers, as the server lists them.
    jobs: Vec<Job>,
    /// The queue name of the printer picked in the sidebar.
    picked: Option<String>,
    /// Where to look when no printer is busy, best first.
    usual: Vec<String>,
    /// Jobs not to show: being deleted, or deleted and not yet gone from the server's list.
    hidden: BTreeSet<i32>,
    deleted: Vec<Deleted>,
    moved: Option<Moved>,
    /// Jobs on their way back, to be selected when they are listed again.
    returning: BTreeSet<i32>,
    pub rows: Vec<Row>,
    /// Finished jobs, newest first, as last read.
    finished: Vec<Job>,
    tab: Tab,
    /// Rows keep their places: the pointer is over the list, or something lies over it.
    held: bool,
    /// The order just asked for, shown until the server reports.
    wanted: Vec<i32>,
    pub selected: BTreeSet<i32>,
    /// The job the keyboard is on.
    pub cursor: Option<i32>,
    /// Where a range selection began.
    anchor: Option<i32>,
    /// The printer the last test page went to, and when.
    test_page: Option<(String, Instant)>,
}

impl Model {
    pub fn update(&mut self, snapshot: Snapshot) {
        self.link = Link::Up;
        self.wanted.clear();
        self.printers = snapshot.printers;
        self.printers
            .sort_by_key(|p| (p.title.to_lowercase(), p.name.clone()));
        self.jobs = snapshot.jobs;
        // A job that has left the queue needs no hiding, and its number may come back.
        let pending = |id: &i32| self.deleted.iter().any(|d| d.id == *id);
        let listed = |id: &i32| self.jobs.iter().any(|j| j.id == *id);
        self.hidden.retain(|id| listed(id) || pending(id));
        if self.picked.is_none() {
            self.picked = self.first_look().map(|p| p.name.clone());
        }
        self.rebuild();
        let back: BTreeSet<i32> = self
            .live()
            .map(|j| j.id)
            .filter(|id| self.returning.contains(id))
            .collect();
        if let Some(&first) = back.first() {
            self.select_only(first);
            self.selected = back;
            self.returning.clear();
        }
    }

    pub fn lost(&mut self) {
        self.link = Link::Lost;
        self.printers.clear();
        self.jobs.clear();
        self.wanted.clear();
        self.rows.clear();
        self.prune();
    }

    /// The printers to look at first when none is busy, best first. Takes effect with the
    /// next list, if no printer is picked by then.
    pub fn set_usual(&mut self, printers: Vec<String>) {
        self.usual = printers;
    }

    /// Where to look first: a busy printer, else the first of the usual ones that is still
    /// there, else the first by name. Picked once, so that later lists move nobody.
    fn first_look(&self) -> Option<&Printer> {
        let usual = |name: &String| self.printers.iter().find(|p| &p.name == name);
        self.busiest()
            .or_else(|| self.usual.iter().find_map(usual))
            .or_else(|| self.printers.first())
    }

    /// A printer with a job on it, else one with jobs waiting.
    fn busiest(&self) -> Option<&Printer> {
        let printing = |p: &Printer| {
            self.queued(&p.name)
                .any(|j| j.state == JobState::Processing)
        };
        let waiting = |p: &Printer| self.queued(&p.name).next().is_some();
        self.printers
            .iter()
            .find(|p| printing(p))
            .or_else(|| self.printers.iter().find(|p| waiting(p)))
    }

    /// The printer on screen: the picked one, or the first.
    pub fn printer(&self) -> Option<&Printer> {
        self.printers
            .iter()
            .find(|p| Some(&p.name) == self.picked.as_ref())
            .or_else(|| self.printers.first())
    }

    /// Makes the printer on screen the picked one, so that another does not take its place when the list changes.
    pub fn stay(&mut self) {
        self.picked = self.printer().map(|p| p.name.clone());
    }

    pub fn pick(&mut self, printer: &str) {
        self.picked = Some(printer.into());
        self.rows.clear();
        self.wanted.clear();
        self.clear_selection();
        self.cursor = None;
        self.rebuild();
    }

    /// The jobs waiting or printing on `printer`, without the deleted ones.
    pub fn queued<'a>(&'a self, printer: &'a str) -> impl Iterator<Item = &'a Job> {
        self.jobs
            .iter()
            .filter(move |j| j.printer == printer && !self.hidden.contains(&j.id))
    }

    /// A job whose row can be worked on.
    pub fn job(&self, id: i32) -> Option<&Job> {
        self.live().find(|j| j.id == id)
    }

    fn live(&self) -> impl Iterator<Item = &Job> {
        self.rows.iter().filter(|r| !r.gone).map(|r| &r.job)
    }

    /// Whether rows stay where they are while jobs come and go.
    pub fn keep_places(&mut self, keep: bool) {
        if self.held != keep {
            self.held = keep;
            self.rebuild();
        }
    }

    fn rebuild(&mut self) {
        let Some(printer) = self.printer().map(|p| p.name.clone()) else {
            self.rows.clear();
            self.prune();
            return;
        };
        let jobs: Vec<Job> = match self.tab {
            Tab::Queue => {
                let mut jobs: Vec<Job> = self.queued(&printer).cloned().collect();
                reorder(&mut jobs, &self.wanted, |j| j.id);
                jobs
            }
            Tab::Finished => self
                .finished
                .iter()
                .filter(|j| j.printer == printer)
                .cloned()
                .collect(),
            Tab::Setup => Vec::new(),
        };
        let previous = if self.held { &self.rows[..] } else { &[] };
        self.rows = settle(previous, jobs);
        self.prune();
    }

    /// Forgets selected jobs that have no row to show it on.
    fn prune(&mut self) {
        let live: BTreeSet<i32> = self.live().map(|j| j.id).collect();
        self.selected.retain(|id| live.contains(id));
        if self.cursor.is_some_and(|id| !live.contains(&id)) {
            self.cursor = None;
        }
    }

    pub fn tab(&self) -> Tab {
        self.tab
    }

    pub fn show(&mut self, tab: Tab) {
        if self.tab != tab {
            self.tab = tab;
            self.rows.clear();
            self.clear_selection();
            self.cursor = None;
            self.rebuild();
        }
    }

    pub fn set_finished(&mut self, jobs: Vec<Job>) {
        self.finished = jobs;
        if self.tab == Tab::Finished {
            self.rebuild();
        }
    }

    /// Whether what is on screen needs the finished jobs.
    pub fn wants_finished(&self) -> bool {
        self.tab == Tab::Finished || self.rows.iter().any(|r| r.gone)
    }

    /// The job is wanted again.
    pub fn print_again(&mut self, id: i32) -> Act {
        self.hidden.remove(&id);
        Act::PrintAgain(id)
    }

    /// A job as the server last reported it, in the queue or finished.
    pub fn latest(&self, id: i32) -> Option<&Job> {
        let mut all = self.jobs.iter().chain(&self.finished);
        all.find(|j| j.id == id)
    }

    /// The jobs of `printer` with those deleted and still to be taken back, in the server's order.
    pub fn listed<'a>(&'a self, printer: &'a str) -> impl Iterator<Item = &'a Job> {
        self.jobs.iter().filter(move |j| {
            j.printer == printer && (!self.hidden.contains(&j.id) || self.pending(j.id).is_some())
        })
    }

    /// For a deleted job that can still be taken back: whether it was printing.
    pub fn pending(&self, id: i32) -> Option<bool> {
        self.deleted.iter().find(|d| d.id == id).map(|d| d.printing)
    }

    fn printer_of(&self, job: &Job) -> Option<&Printer> {
        self.printers.iter().find(|p| p.name == job.printer)
    }

    /// What a row that has left says: how its job ended, as far as is known.
    pub fn ending(&self, id: i32) -> JobStatus {
        if self.hidden.contains(&id) {
            return JobStatus::Deleted;
        }
        let was = self.rows.iter().find(|r| r.job.id == id);
        if let (Some(row), Some(job)) = (was, self.latest(id))
            && !job.state.is_finished()
            && job.printer != row.job.printer
        {
            return JobStatus::Moved;
        }
        match self.latest(id) {
            Some(job) => JobStatus::of(job, self.printer_of(job)),
            None => JobStatus::Finished,
        }
    }

    /// A click on a row, with Ctrl (one more or one less) or Shift (all from the last).
    pub fn click(&mut self, id: i32, ctrl: bool, shift: bool) {
        if self.job(id).is_none() {
            return;
        }
        if shift {
            self.select_range(self.anchor.or(self.cursor).unwrap_or(id), id);
        } else if ctrl {
            if !self.selected.remove(&id) {
                self.selected.insert(id);
            }
            self.anchor = Some(id);
        } else {
            self.selected = BTreeSet::from([id]);
            self.anchor = Some(id);
        }
        self.cursor = Some(id);
    }

    fn select_range(&mut self, from: i32, to: i32) {
        let ids: Vec<i32> = self.live().map(|j| j.id).collect();
        let at = |id| ids.iter().position(|&i| i == id);
        if let (Some(a), Some(b)) = (at(from), at(to)) {
            self.selected = ids[a.min(b)..=a.max(b)].iter().copied().collect();
            self.anchor = Some(from);
        }
    }

    /// Up (-1) or down (1) with the keyboard; `extend` selects all passed.
    pub fn step(&mut self, by: isize, extend: bool) {
        let ids: Vec<i32> = self.live().map(|j| j.id).collect();
        if ids.is_empty() {
            return;
        }
        let last = ids.len() - 1;
        let next = match self.cursor.and_then(|c| ids.iter().position(|&i| i == c)) {
            Some(at) => at.saturating_add_signed(by).min(last),
            // Up and End start at the bottom; everything else at the top.
            None if by == -1 || by == isize::MAX => last,
            None => 0,
        };
        let id = ids[next];
        let from = self.anchor.or(self.cursor).unwrap_or(id);
        self.cursor = Some(id);
        if extend {
            self.select_range(from, id);
        } else {
            self.selected = BTreeSet::from([id]);
            self.anchor = Some(id);
        }
    }

    pub fn select_all(&mut self) {
        self.selected = self.live().map(|j| j.id).collect();
    }

    pub fn clear_selection(&mut self) {
        self.selected.clear();
        self.anchor = None;
    }

    /// The selected jobs in the order they are listed.
    pub fn selection(&self) -> Vec<i32> {
        self.live()
            .map(|j| j.id)
            .filter(|id| self.selected.contains(id))
            .collect()
    }

    /// The jobs that can change places, in order.
    pub fn movable(&self) -> Vec<i32> {
        let Some(printer) = self.printer() else {
            return Vec::new();
        };
        self.live()
            .filter(|j| job_controls(j, printer).reorder)
            .map(|j| j.id)
            .collect()
    }

    /// The order a move would give, or `None` if it changes nothing.
    fn moved(&self, ids: &[i32], to: Move) -> Option<Vec<i32>> {
        let movable = self.movable();
        let order = move_order(&movable, ids, to);
        (order != movable).then_some(order)
    }

    pub fn can_move(&self, ids: &[i32], to: Move) -> bool {
        self.moved(ids, to).is_some()
    }

    pub fn move_jobs(&mut self, ids: &[i32], to: Move) -> Option<Act> {
        let order = self.moved(ids, to)?;
        let printer = self.printer()?.name.clone();
        reorder(&mut self.rows, &order, |r| r.job.id);
        self.wanted = order.clone();
        Some(Act::Order {
            printer,
            ids: order,
        })
    }

    /// The printers other than the one on screen, with their places in [`Model::printers`].
    pub fn others(&self) -> Vec<(usize, &Printer)> {
        let here = self.printer().map(|p| p.name.clone());
        let others = self.printers.iter().enumerate();
        others
            .filter(|(_, p)| Some(&p.name) != here.as_ref())
            .collect()
    }

    /// Sends jobs to the printer at place `to`. Deletions on offer become final first: Undo is
    /// for the latest thing done.
    pub fn move_to(&mut self, ids: &[i32], to: usize) -> Vec<Act> {
        let Some(from) = self.printer().cloned() else {
            return Vec::new();
        };
        let Some(target) = self.printers.get(to).filter(|p| p.name != from.name) else {
            return Vec::new();
        };
        let (queue, name) = (target.name.clone(), target.title.clone());
        let jobs: Vec<&Job> = ids
            .iter()
            .filter_map(|&id| self.job(id))
            .filter(|job| job_controls(job, &from).move_to)
            .collect();
        if jobs.is_empty() {
            return Vec::new();
        }
        let title = (jobs.len() == 1).then(|| crate::words::job_title(jobs[0]));
        let ids: Vec<i32> = jobs.iter().map(|j| j.id).collect();
        let next = self.after(&ids);
        let mut acts: Vec<Act> = self.commit().into_iter().collect();
        self.moved = Some(Moved {
            ids: ids.clone(),
            from: from.name,
            title,
            to: name,
        });
        if let Some(id) = next {
            self.select_only(id);
        }
        acts.push(Act::MoveTo { ids, to: queue });
        acts
    }

    /// The job a drop on row `target` puts the dragged ones in front of.
    pub fn drop_before(&self, ids: &[i32], target: usize) -> Option<i32> {
        let movable = self.movable();
        let others = self.rows.iter().filter(|r| !ids.contains(&r.job.id));
        others
            .skip(target)
            .map(|r| r.job.id)
            .find(|id| movable.contains(id))
    }

    /// Something asked for did not happen: show what the server last said.
    pub fn refused(&mut self) {
        self.moved = None;
        self.returning.clear();
        if !self.wanted.is_empty() {
            self.wanted.clear();
            self.rows.clear();
            self.rebuild();
        }
    }

    /// Asks for a test page on `printer`. A second press right after the first asks for
    /// nothing.
    pub fn test_page(&mut self, printer: &str, now: Instant) -> Option<Act> {
        let again = self.test_page.as_ref().is_some_and(|(to, at)| {
            to == printer && now.duration_since(*at) < Duration::from_secs(3)
        });
        if again {
            return None;
        }
        self.test_page = Some((printer.to_owned(), now));
        Some(Act::TestPage(printer.to_owned()))
    }

    /// Takes jobs off the list. Those on a printer that can hold them can be taken back until
    /// [`Model::commit`].
    pub fn delete(&mut self, ids: &[i32]) -> Option<Act> {
        let (mut undoable, mut at_once) = (Vec::new(), Vec::new());
        for &id in ids {
            if self.hidden.contains(&id) {
                continue;
            }
            let Some(job) = self.jobs.iter().find(|j| j.id == id) else {
                continue;
            };
            let Some(printer) = self.printer_of(job) else {
                continue;
            };
            if !job_controls(job, printer).delete {
                continue;
            }
            if printer.operations.has(op::HOLD_JOB) {
                undoable.push(id);
                self.deleted.push(Deleted {
                    id,
                    title: crate::words::job_title(job),
                    printing: job.state == JobState::Processing,
                });
            } else {
                at_once.push(id);
            }
        }
        if undoable.is_empty() && at_once.is_empty() {
            return None;
        }
        let next = self.after(ids);
        self.moved = None;
        self.hidden.extend(undoable.iter().chain(&at_once));
        self.rebuild();
        if let Some(id) = next {
            self.select_only(id);
        }
        Some(Act::Delete { undoable, at_once })
    }

    /// The job to select when `gone` leave the list and one of them is the selected one: the
    /// next that stays, else the one before.
    fn after(&self, gone: &[i32]) -> Option<i32> {
        let holds = |id: &i32| self.selected.contains(id) || self.cursor == Some(*id);
        if !gone.iter().any(holds) {
            return None;
        }
        let ids: Vec<i32> = self.live().map(|j| j.id).collect();
        let last = ids.iter().rposition(|id| gone.contains(id))?;
        let stays = |id: &&i32| !gone.contains(id);
        let below = ids[last + 1..].iter().find(stays);
        below
            .or_else(|| ids[..last].iter().rev().find(stays))
            .copied()
    }

    fn select_only(&mut self, id: i32) {
        self.selected = BTreeSet::from([id]);
        self.anchor = Some(id);
        self.cursor = Some(id);
    }

    /// What the toast says while Undo is on offer.
    pub fn notice(&self) -> Option<Notice> {
        match self.deleted.as_slice() {
            [] => self.moved.as_ref().map(|m| Notice::Moved {
                title: m.title.clone(),
                count: m.ids.len(),
                to: m.to.clone(),
            }),
            [one] if one.printing => Some(Notice::Stopped(one.title.clone())),
            [one] => Some(Notice::Deleted(one.title.clone())),
            several => Some(Notice::Several(several.len())),
        }
    }

    pub fn undo(&mut self) -> Option<Act> {
        if let Some(moved) = self.moved.take() {
            self.returning = moved.ids.iter().copied().collect();
            return Some(Act::MoveTo {
                ids: moved.ids,
                to: moved.from,
            });
        }
        let ids: Vec<i32> = self.deleted.iter().map(|d| d.id).collect();
        self.take_back(ids)
    }

    /// Takes back one deletion and leaves the others on offer.
    pub fn undo_one(&mut self, id: i32) -> Option<Act> {
        self.pending(id)?;
        self.take_back(vec![id])
    }

    fn take_back(&mut self, ids: Vec<i32>) -> Option<Act> {
        if ids.is_empty() {
            return None;
        }
        self.deleted.retain(|d| !ids.contains(&d.id));
        for id in &ids {
            self.hidden.remove(id);
        }
        self.rebuild();
        // What came back is selected, where it is on screen.
        let back: BTreeSet<i32> = self
            .live()
            .map(|j| j.id)
            .filter(|id| ids.contains(id))
            .collect();
        if let Some(&first) = back.first() {
            self.select_only(first);
            self.selected = back;
        }
        Some(Act::Undo(ids))
    }

    /// Undo is off the offer: the jobs are canceled for good.
    pub fn commit(&mut self) -> Option<Act> {
        self.moved = None;
        if self.deleted.is_empty() {
            return None;
        }
        self.deleted.clear();
        Some(Act::Commit)
    }

    /// The server did not take these off its queue after all.
    pub fn not_deleted(&mut self, ids: &[i32]) {
        self.deleted.retain(|d| !ids.contains(&d.id));
        for id in ids {
            self.hidden.remove(id);
        }
        self.rebuild();
    }
}

/// The rows for `jobs`, keeping the places of those in `previous`: a row whose job has left
/// stays, and new jobs go to the end.
fn settle(previous: &[Row], jobs: Vec<Job>) -> Vec<Row> {
    let mut jobs: Vec<Option<Job>> = jobs.into_iter().map(Some).collect();
    let mut rows: Vec<Row> = previous
        .iter()
        .map(|row| {
            let now = jobs
                .iter_mut()
                .find(|j| j.as_ref().is_some_and(|j| j.id == row.job.id))
                .and_then(Option::take);
            match now {
                Some(job) => Row { job, gone: false },
                None => Row {
                    job: row.job.clone(),
                    gone: true,
                },
            }
        })
        .collect();
    rows.extend(
        jobs.into_iter()
            .flatten()
            .map(|job| Row { job, gone: false }),
    );
    rows
}

/// Puts the items named in `order` into that order, in the places they take up between them.
/// The rest stay where they are.
pub fn reorder<T: Clone>(items: &mut [T], order: &[i32], id: impl Fn(&T) -> i32) {
    let places: Vec<usize> = (0..items.len())
        .filter(|&i| order.contains(&id(&items[i])))
        .collect();
    let named: Vec<T> = order
        .iter()
        .filter_map(|&wanted| items.iter().find(|item| id(item) == wanted).cloned())
        .collect();
    for (place, item) in places.into_iter().zip(named) {
        items[place] = item;
    }
}

/// `queue` after moving `ids` (those of it that are there) as one block.
fn move_order(queue: &[i32], ids: &[i32], to: Move) -> Vec<i32> {
    let block: Vec<i32> = queue.iter().copied().filter(|i| ids.contains(i)).collect();
    let rest: Vec<i32> = queue.iter().copied().filter(|i| !ids.contains(i)).collect();
    let Some(first) = queue.iter().position(|i| ids.contains(i)) else {
        return queue.to_vec();
    };
    // Where the block goes, counted among the others.
    let at = match to {
        Move::Next => 0,
        Move::Up => first.saturating_sub(1),
        Move::Down => (first + 1).min(rest.len()),
        Move::Before(Some(before)) => match rest.iter().position(|&i| i == before) {
            Some(at) => at,
            None => return queue.to_vec(),
        },
        Move::Before(None) => rest.len(),
    };
    let mut order = rest;
    order.splice(at..at, block);
    order
}

/// The progress bar of a job.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Bar {
    /// Filled as far as this part.
    Part(f32),
    /// It prints, and how far it is cannot be told.
    Moving,
}

impl Bar {
    /// The bar where nothing may move: empty while no page is counted, and none without a total.
    pub fn still(self, total: Option<u32>) -> Option<f32> {
        match self {
            Bar::Part(part) => Some(part),
            Bar::Moving => total.filter(|t| *t > 0).map(|_| 0.0),
        }
    }
}

/// A job's progress bar, or `None` for no bar. One that starts over shows an empty bar.
pub fn progress(status: JobStatus, pages_done: u32, total: Option<u32>) -> Option<Bar> {
    let total = total.filter(|t| *t > 0);
    match status {
        JobStatus::StartsOver => Some(Bar::Part(0.0)),
        // In trouble before the first page there is nothing a bar could show.
        JobStatus::Trouble(_) if pages_done == 0 => None,
        JobStatus::Printing { .. } if pages_done == 0 => Some(Bar::Moving),
        JobStatus::Printing { .. } | JobStatus::Trouble(_) => {
            let known = total
                .filter(|&total| pages_done <= total)
                .map(|total| Bar::Part(pages_done as f32 / total as f32));
            known.or_else(|| (!status.is_trouble()).then_some(Bar::Moving))
        }
        _ => None,
    }
}

/// What a row says of how far a job is, for a document of `file_pages` pages: its status, the
/// pages the printer is done with, and how many it has to do.
pub fn how_far(
    job: &Job,
    printer: Option<&Printer>,
    file_pages: Option<u32>,
) -> (JobStatus, u32, Option<u32>) {
    let (done, total) = job.sides(file_pages);
    let status = match JobStatus::of(job, printer) {
        JobStatus::Printing { .. } => JobStatus::Printing { pages_done: done },
        other => other,
    };
    (status, done, total)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use pressman_core::Operations;

    pub fn printer(name: &str, operations: &[u16]) -> Printer {
        Printer {
            name: name.into(),
            title: name.into(),
            operations: Operations(operations.iter().copied().collect()),
            ..Default::default()
        }
    }

    pub const ALL: &[u16] = &[0x08, 0x0C, 0x0D, 0x0E, 0x10, 0x11, 0x14];

    pub fn job(id: i32, printer: &str, state: JobState) -> Job {
        Job {
            id,
            printer: printer.into(),
            title: Some(format!("{id}.pdf")),
            state,
            priority: 50,
            ..Default::default()
        }
    }

    fn model(operations: &[u16]) -> Model {
        let mut model = Model::default();
        model.update(Snapshot {
            printers: vec![printer("attic", operations), printer("den", operations)],
            jobs: vec![
                job(1, "attic", JobState::Processing),
                job(2, "den", JobState::Pending),
                job(3, "attic", JobState::Pending),
                job(4, "attic", JobState::Held),
            ],
        });
        model
    }

    fn shown(model: &Model) -> Vec<i32> {
        model.rows.iter().map(|r| r.job.id).collect()
    }

    fn deletes(act: Option<Act>) -> (Vec<i32>, Vec<i32>) {
        match act {
            Some(Act::Delete { undoable, at_once }) => (undoable, at_once),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn the_list_is_the_picked_printers() {
        let mut m = model(ALL);
        assert_eq!(shown(&m), [1, 3, 4]);
        m.pick("den");
        assert_eq!(shown(&m), [2]);
        // A printer that went away leaves the first one.
        m.pick("gone");
        assert_eq!(shown(&m), [1, 3, 4]);
    }

    #[test]
    fn a_deleted_job_leaves_the_list_until_undone() {
        let mut m = model(ALL);
        m.click(3, false, false);
        assert_eq!(deletes(m.delete(&[3])), (vec![3], vec![]));
        assert_eq!((shown(&m), m.selection()), (vec![1, 4], vec![4]));
        assert_eq!(m.notice(), Some(Notice::Deleted("3.pdf".into())));
        assert!(matches!(m.undo(), Some(Act::Undo(ids)) if ids == [3]));
        assert_eq!((shown(&m), m.selection()), (vec![1, 3, 4], vec![3]));
        assert_eq!(m.notice(), None);
        assert!(m.undo().is_none());
    }

    #[test]
    fn a_job_sent_to_another_printer_can_be_taken_back() {
        let mut m = model(&[0x08, 0x0C, 0x400D]);
        let den = m.others()[0].0;
        m.delete(&[4]);
        m.click(3, false, false);
        let acts = m.move_to(&[3], den);
        // The deletion on offer is final first.
        assert!(matches!(
            &acts[..],
            [Act::Commit, Act::MoveTo { ids, to }] if ids == &[3] && to == "den"
        ));
        assert_eq!(
            m.notice(),
            Some(Notice::Moved {
                title: Some("3.pdf".into()),
                count: 1,
                to: "den".into()
            })
        );
        assert!(matches!(
            m.undo(),
            Some(Act::MoveTo { ids, to }) if ids == [3] && to == "attic"
        ));
        assert_eq!(m.notice(), None);
        m.move_to(&[3], den);
        m.refused();
        assert_eq!(m.notice(), None);
        assert!(m.undo().is_none());
        // Not to the printer it is on, and not where the server cannot move.
        assert!(m.move_to(&[3], 1 - den).is_empty());
        let mut m = model(&[0x08]);
        assert!(m.move_to(&[3], den).is_empty());
    }

    #[test]
    fn deletions_add_up_until_committed() {
        let mut m = model(ALL);
        m.delete(&[1]);
        assert_eq!(m.notice(), Some(Notice::Stopped("1.pdf".into())));
        m.delete(&[4]);
        assert_eq!(m.notice(), Some(Notice::Several(2)));
        assert!(matches!(m.commit(), Some(Act::Commit)));
        // Still on the server's list, and still not shown.
        assert_eq!(shown(&m), [3]);
        assert!(m.commit().is_none());
        assert!(m.undo().is_none());
    }

    #[test]
    fn one_printers_deletion_is_taken_back_alone() {
        let mut m = model(ALL);
        // Job 2 is on the printer that is not on screen.
        assert_eq!(deletes(m.delete(&[2, 3])), (vec![2, 3], vec![]));
        let listed = |m: &Model, p: &str| m.listed(p).map(|j| j.id).collect::<Vec<_>>();
        assert_eq!(listed(&m, "den"), [2]);
        assert_eq!((m.pending(2), m.pending(1)), (Some(false), None));
        assert!(matches!(m.undo_one(2), Some(Act::Undo(ids)) if ids == [2]));
        assert_eq!((m.pending(2), m.pending(3)), (None, Some(false)));
        assert!(m.undo_one(2).is_none());
        assert_eq!(m.queued("den").count(), 1);
        m.commit();
        assert_eq!(listed(&m, "attic"), [1, 4]);
    }

    #[test]
    fn without_hold_a_job_goes_at_once_and_without_cancel_not_at_all() {
        let mut m = model(&[0x08]);
        assert_eq!(deletes(m.delete(&[3])), (vec![], vec![3]));
        assert_eq!(m.notice(), None);
        let mut m = model(&[0x0C]);
        assert!(m.delete(&[3]).is_none());
        assert_eq!(shown(&m), [1, 3, 4]);
    }

    #[test]
    fn a_refused_deletion_comes_back() {
        let mut m = model(ALL);
        m.delete(&[3, 4]);
        m.not_deleted(&[4]);
        assert_eq!(shown(&m), [1, 4]);
        assert_eq!(m.notice(), Some(Notice::Deleted("3.pdf".into())));
    }

    fn update(m: &mut Model, jobs: Vec<Job>) {
        let printers = m.printers.clone();
        m.update(Snapshot { printers, jobs });
    }

    fn gone(model: &Model) -> Vec<i32> {
        let gone = model.rows.iter().filter(|r| r.gone);
        gone.map(|r| r.job.id).collect()
    }

    #[test]
    fn under_the_pointer_rows_stay_and_new_ones_go_to_the_end() {
        let mut m = model(ALL);
        m.keep_places(true);
        // Job 1 finished, job 4 was moved ahead of job 3, job 5 is new and prints first.
        update(
            &mut m,
            vec![
                job(5, "attic", JobState::Processing),
                job(4, "attic", JobState::Held),
                job(3, "attic", JobState::Pending),
            ],
        );
        assert_eq!(shown(&m), [1, 3, 4, 5]);
        assert_eq!(gone(&m), [1]);
        assert_eq!(m.ending(1), JobStatus::Finished);
        assert!(m.job(1).is_none());
        // It stays gone over further changes, and says how it ended once that is known.
        update(&mut m, vec![job(3, "attic", JobState::Processing)]);
        assert_eq!(shown(&m), [1, 3, 4, 5]);
        assert_eq!(gone(&m), [1, 4, 5]);
        m.set_finished(vec![job(4, "attic", JobState::Canceled)]);
        assert_eq!(m.ending(4), JobStatus::Deleted);
        m.keep_places(false);
        assert_eq!(shown(&m), [3]);
    }

    #[test]
    fn a_deletion_under_the_pointer_leaves_its_row_and_undo_fills_it() {
        let mut m = model(ALL);
        m.keep_places(true);
        m.delete(&[3]);
        assert_eq!((shown(&m), gone(&m)), (vec![1, 3, 4], vec![3]));
        assert_eq!(m.ending(3), JobStatus::Deleted);
        assert!(m.delete(&[3]).is_none());
        m.undo();
        assert_eq!((shown(&m), gone(&m)), (vec![1, 3, 4], vec![]));
    }

    #[test]
    fn selecting_with_the_mouse_and_keys() {
        let mut m = model(ALL);
        m.click(3, false, false);
        assert_eq!(m.selection(), [3]);
        m.click(1, true, false);
        assert_eq!(m.selection(), [1, 3]);
        m.click(1, true, false);
        assert_eq!(m.selection(), [3]);
        m.click(1, false, false);
        m.click(4, false, true);
        assert_eq!(m.selection(), [1, 3, 4]);
        m.click(3, false, true);
        assert_eq!(m.selection(), [1, 3]);
        m.clear_selection();
        m.cursor = None;
        m.step(1, false);
        assert_eq!((m.cursor, m.selection()), (Some(1), vec![1]));
        m.step(1, true);
        m.step(1, true);
        assert_eq!((m.cursor, m.selection()), (Some(4), vec![1, 3, 4]));
        m.step(1, false);
        assert_eq!(m.selection(), [4]);
        m.step(-1, false);
        assert_eq!(m.selection(), [3]);
        m.select_all();
        assert_eq!(m.selection(), [1, 3, 4]);
        // A job that leaves takes its selection along.
        update(&mut m, vec![job(3, "attic", JobState::Pending)]);
        assert_eq!(m.selected.iter().copied().collect::<Vec<_>>(), [3]);
    }

    #[test]
    fn moves_as_a_block() {
        let queue = [10, 11, 12, 13];
        let order = |ids: &[i32], to| move_order(&queue, ids, to);
        assert_eq!(order(&[12], Move::Next), [12, 10, 11, 13]);
        assert_eq!(order(&[12], Move::Up), [10, 12, 11, 13]);
        assert_eq!(order(&[11], Move::Down), [10, 12, 11, 13]);
        assert_eq!(order(&[13], Move::Down), queue);
        assert_eq!(order(&[10], Move::Up), queue);
        assert_eq!(order(&[13, 11], Move::Next), [11, 13, 10, 12]);
        assert_eq!(order(&[11, 13], Move::Up), [11, 13, 10, 12]);
        assert_eq!(order(&[10, 12], Move::Down), [11, 10, 12, 13]);
        assert_eq!(order(&[10], Move::Before(Some(13))), [11, 12, 10, 13]);
        assert_eq!(order(&[10], Move::Before(None)), [11, 12, 13, 10]);
        assert_eq!(order(&[10], Move::Before(Some(10))), queue);
        assert_eq!(order(&[99], Move::Next), queue);
    }

    #[test]
    fn a_drop_goes_before_the_waiting_job_found_there() {
        let m = model(ALL);
        // Rows 1 (printing), 3, 4; row 4 is dragged, so 1 and 3 are the others.
        assert_eq!(m.drop_before(&[4], 0), Some(3));
        assert_eq!(m.drop_before(&[4], 1), Some(3));
        assert_eq!(m.drop_before(&[4], 2), None);
        assert_eq!(m.drop_before(&[3], 1), Some(4));
    }

    #[test]
    fn a_move_shows_at_once_and_goes_back_if_refused() {
        let mut m = model(ALL);
        // The printing job is not one that moves.
        assert_eq!(m.movable(), [3, 4]);
        assert!(!m.can_move(&[1], Move::Down));
        assert!(!m.can_move(&[3], Move::Up));
        let act = m.move_jobs(&[4], Move::Next);
        assert!(matches!(act, Some(Act::Order { ids, .. }) if ids == [4, 3]));
        assert_eq!(shown(&m), [1, 4, 3]);
        m.delete(&[1]);
        assert_eq!(shown(&m), [4, 3]);
        m.undo();
        m.refused();
        assert_eq!(shown(&m), [1, 3, 4]);
        assert!(!model(&[0x0C]).can_move(&[4], Move::Next));
    }

    #[test]
    fn a_deleted_job_printed_again_is_shown_again() {
        let mut m = model(ALL);
        m.delete(&[3]);
        m.commit();
        assert!(matches!(m.print_again(3), Act::PrintAgain(3)));
        let jobs = vec![job(3, "attic", JobState::Pending)];
        update(&mut m, jobs);
        assert_eq!(shown(&m), [3]);
    }

    #[test]
    fn a_double_press_prints_one_test_page() {
        let mut m = Model::default();
        let start = Instant::now();
        let mut press = |printer: &str, ms| {
            let act = m.test_page(printer, start + Duration::from_millis(ms));
            matches!(act, Some(Act::TestPage(to)) if to == printer)
        };
        assert!(press("attic", 0));
        assert!(!press("attic", 200));
        assert!(press("studio", 400));
        assert!(!press("studio", 2000));
        assert!(press("studio", 3500));
    }
}

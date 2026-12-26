//! The page pictures and page counts of the jobs shown, read in the background and kept by job.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use cosmic::app::Task;
use cosmic::iced::futures::StreamExt;
use cosmic::iced::futures::channel::mpsc;
use cosmic::iced::{ContentFit, Length};
use cosmic::widget::image::Handle;
use cosmic::{Element, widget};
use print_queue_core::{Client, Job, JobState};

use crate::clock;
use crate::preview::{Key, Preview, Previewer};
use crate::ui::rows;

/// What a job's file showed.
struct Seen {
    pages: Option<u32>,
    picture: Option<Handle>,
}

pub struct Pictures {
    previewer: Previewer,
    /// By job; a job asked about and not yet read is in `asked` only.
    seen: HashMap<Key, Seen>,
    asked: HashSet<Key>,
}

impl Pictures {
    /// Also gives the task that brings what was read, to be passed to [`Pictures::read`].
    pub fn start<M: Send + 'static>(
        client: Client,
        message: impl Fn(Key, Arc<Preview>) -> M + Send + 'static,
    ) -> (Pictures, Task<M>) {
        let (read, previews) = mpsc::unbounded();
        let previewer = Previewer::start(client, move |key, preview| {
            let _ = read.unbounded_send((key, preview));
        });
        let task = Task::run(
            previews.map(move |(key, preview)| message(key, Arc::new(preview))),
            cosmic::Action::App,
        );
        let pictures = Pictures {
            previewer,
            seen: HashMap::new(),
            asked: HashSet::new(),
        };
        (pictures, task)
    }

    /// Asks for a job's file, once. Only this user's own: an administrator of the server can
    /// read anyone's, and other people's pages are not ours to show.
    pub fn ask(&mut self, job: &Job) {
        let key = (job.id, job.created);
        if job.mine && self.asked.insert(key) {
            self.previewer.ask(key);
        }
    }

    /// Asks for the files of the jobs that are on a printer, or were, whether or not a list shows
    /// them: how many pages there are tells whether an empty tray is trouble.
    pub fn ask_printing<'a>(&mut self, jobs: impl Iterator<Item = &'a Job>) {
        for job in jobs.filter(|j| j.state == JobState::Processing || j.pages_done > 0) {
            self.ask(job);
        }
    }

    pub fn read(&mut self, key: Key, preview: &Preview) {
        say!(
            "{} job {} read: {} pages, {}",
            clock(),
            key.0,
            preview.pages.map_or("unknown".into(), |p| p.to_string()),
            if preview.picture.is_some() {
                "picture"
            } else {
                "no picture"
            },
        );
        let picture = preview
            .picture
            .as_ref()
            .map(|p| Handle::from_rgba(p.width, p.height, p.rgba.clone()));
        let pages = preview.pages;
        self.seen.insert(key, Seen { pages, picture });
    }

    /// Jobs whose file gave no picture are asked about again by the next [`Pictures::ask`].
    pub fn forget_failed(&mut self) {
        self.seen.retain(|key, seen| {
            let read = seen.picture.is_some();
            if !read {
                self.asked.remove(key);
            }
            read
        });
    }

    /// Lets go of what was read of jobs other than these.
    pub fn keep<'a>(&mut self, jobs: impl Iterator<Item = &'a Job>) {
        let kept: HashSet<Key> = jobs.map(|j| (j.id, j.created)).collect();
        self.seen.retain(|key, _| kept.contains(key));
        self.asked.retain(|key| kept.contains(key));
    }

    /// The pages in a job's file, when they could be counted.
    pub fn pages(&self, job: &Job) -> Option<u32> {
        self.seen.get(&(job.id, job.created))?.pages
    }

    /// The first page of a job's file `height` high, or a sign for its kind.
    pub fn picture<'a, M: 'a>(&'a self, job: &Job, height: f32, faint: bool) -> Element<'a, M> {
        let found = self.seen.get(&(job.id, job.created));
        let Some(handle) = found.and_then(|s| s.picture.as_ref()) else {
            return rows::sign_page(job, height, faint);
        };
        let picture = widget::image(handle.clone())
            .content_fit(ContentFit::Contain)
            .opacity(if faint { 0.4_f32 } else { 1.0 })
            .width(Length::Fill)
            .height(Length::Fill);
        widget::container(picture)
            .center_x(Length::Fixed((height * 0.76).round()))
            .center_y(Length::Fixed(height))
            .into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use print_queue_core::Server;

    #[test]
    fn only_the_files_of_ones_own_jobs_are_asked_for() {
        let client = Client::new(Server::Socket("/nonexistent/cups.sock".into()));
        let (mut pictures, _task) = Pictures::start(client, |_, _| ());
        let job = |id, mine| Job {
            id,
            mine,
            ..Default::default()
        };
        pictures.ask(&job(1, false));
        pictures.ask(&job(2, true));
        assert_eq!(pictures.asked, HashSet::from([(2, None)]));
    }

    #[test]
    fn a_job_on_a_printer_is_asked_about_before_its_first_page_is_out() {
        let client = Client::new(Server::Socket("/nonexistent/cups.sock".into()));
        let (mut pictures, _task) = Pictures::start(client, |_, _| ());
        let job = |id, state, pages_done| Job {
            id,
            mine: true,
            state,
            pages_done,
            ..Default::default()
        };
        let jobs = [
            job(1, JobState::Processing, 0),
            job(2, JobState::Pending, 0),
            job(3, JobState::Held, 0),
            // Stopped on the printer with pages out.
            job(4, JobState::Stopped, 2),
        ];
        pictures.ask_printing(jobs.iter());
        assert_eq!(pictures.asked, HashSet::from([(1, None), (4, None)]));
    }
}

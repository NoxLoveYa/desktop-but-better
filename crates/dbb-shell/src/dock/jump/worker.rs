//! The `dbb-jump` worker (`docs/dock-extras.md` 2.3, 3.8, 3.9): an STA thread that reads jump lists off the UI thread.
//!
//! [`Engine`] is the work, generic over a [`Source`] so the tests run on fakes: find the first AppID candidate that has a
//! jump list file, answer from the [`Cache`] when the write times of its two files are unchanged, else read the pinned
//! items, the custom file and the documented lists, and cut them into sections. [`Worker`] is the thread around it: it
//! parks on its channel (no timer, no watch), and every answer goes to a small mailbox before `notify(ticket)` tells
//! the UI (`WM_APP_JUMP`). An answer nobody waits for any more only fills the cache. After [`IDLE`] without a job the
//! thread ends, the cache with it; the next request starts it again (`dock::menus::jump`).

use std::{
    collections::{HashSet, VecDeque},
    sync::{Arc, Mutex},
    time::Duration,
};

use dbb_win::jumplist::{
    appid::{self, Part, Stamp},
    read::{self, CustomList},
    Destination, Error,
};
use windows::Win32::System::Com::{
    CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE,
};

use super::{
    cache::Cache,
    sections::{self, Options, Sources},
    JumpList, Known,
};
use crate::idle_inbox::{self, Outbox, IDLE};

/// How many entries of a documented list are read: the largest `dock.jump_list_items` and room for pinned repeats.
const READ_DOCUMENTS: u32 = 40;

/// Answers kept for a menu that has not taken them yet; the oldest goes first.
const MAILBOX: usize = 4;

/// What the menu asks for at the right click.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JumpRequest {
    pub ticket: u64,
    /// The AppID candidates (`candidates::candidates`), most likely first.
    pub ids: Vec<String>,
    /// `dock.jump_list_items`.
    pub per_section: usize,
    /// `dbb_win::recent::tracking_on()`, read by the caller at the right click.
    pub tracking: bool,
    /// The app's AUMID and image path, for the "new window" task that is left out.
    pub aumid: Option<String>,
    pub image: Option<String>,
}

/// What comes back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Answer {
    pub ticket: u64,
    /// The AppID that had a jump list file; `None`: no candidate had one (the menu is as before). The removal call takes it.
    pub app_id: Option<String>,
    pub list: JumpList,
}

/// Which task opens a new window: the app's AUMID, its image, the tasks in order → the index of that task. The real one
/// is `actions::jumplist::pick_new_window` (JL3 hands it in).
pub type PickNewWindow =
    Box<dyn Fn(Option<&str>, Option<&str>, &[Destination]) -> Option<usize> + Send>;

/// What the engine reads. [`System`] is the real one.
pub trait Source {
    fn stamp(&self, app_id: &str) -> Stamp;
    fn pinned(&self, app_id: &str) -> Result<Vec<Destination>, Error>;
    fn custom(&self, app_id: &str) -> Result<CustomList, Error>;
    fn documents(&self, app_id: &str, kind: Known, n: u32) -> Result<Vec<Destination>, Error>;
    fn remove(&self, app_id: &str, parsing_name: &str) -> Result<bool, Error>;
}

/// `dbb_win::jumplist` on this PC.
pub struct System;

fn file_of(app_id: &str, part: Part) -> Result<std::path::PathBuf, Error> {
    appid::file(app_id, part).ok_or(Error::File("the Recent folder is not known"))
}

impl Source for System {
    fn stamp(&self, app_id: &str) -> Stamp {
        appid::stamp(app_id)
    }

    fn pinned(&self, app_id: &str) -> Result<Vec<Destination>, Error> {
        read::pinned(&file_of(app_id, Part::Automatic)?)
    }

    fn custom(&self, app_id: &str) -> Result<CustomList, Error> {
        read::custom(&file_of(app_id, Part::Custom)?)
    }

    fn documents(&self, app_id: &str, kind: Known, n: u32) -> Result<Vec<Destination>, Error> {
        read::documents(app_id, kind, n)
    }

    fn remove(&self, app_id: &str, parsing_name: &str) -> Result<bool, Error> {
        read::remove(app_id, parsing_name)
    }
}

/// The work of the worker thread.
pub struct Engine<S> {
    source: S,
    cache: Cache<Sources>,
    pick: PickNewWindow,
    /// AppIDs (hashed) whose failure is already logged.
    logged: HashSet<String>,
}

impl<S: Source> Engine<S> {
    pub fn new(source: S, pick: PickNewWindow) -> Self {
        Self {
            source,
            cache: Cache::default(),
            pick,
            logged: HashSet::new(),
        }
    }

    /// The first candidate with a jump list file and the write times of its files.
    fn find(&self, ids: &[String]) -> Option<(String, Stamp)> {
        ids.iter().find_map(|id| {
            let stamp = self.source.stamp(id);
            (!stamp.is_empty()).then(|| (id.clone(), stamp))
        })
    }

    /// A failure is a `warn` once per AppID, then a `debug`; the text holds neither a path nor an item name (the AppID of
    /// an unpackaged exe is a path, so the log names its hash).
    fn note(&mut self, app_id: &str, what: &str, error: &Error) {
        let hash = appid::hash(app_id);
        if self.logged.insert(format!("{hash}/{what}")) {
            log::warn!("jump list {hash}: {what}: {error}");
        } else {
            log::debug!("jump list {hash}: {what}: {error}");
        }
    }

    /// Reads everything the sections need. Each part fails alone (3.9): the others still show.
    fn read(&mut self, app_id: &str, stamp: Stamp) -> Sources {
        let mut sources = Sources::default();
        if stamp.automatic.is_some() {
            match self.source.pinned(app_id) {
                Ok(p) => sources.pinned = p,
                Err(e) => self.note(app_id, "pinned items", &e),
            }
        }
        if stamp.custom.is_some() {
            match self.source.custom(app_id) {
                Ok(c) => sources.custom = Some(c),
                Err(e) => self.note(app_id, "custom file", &e),
            }
        }
        if stamp.automatic.is_none() {
            return sources;
        }
        for kind in sections::known_wanted(sources.custom.as_ref()) {
            match self.source.documents(app_id, kind, READ_DOCUMENTS) {
                Ok(list) if kind == Known::Recent => sources.recent = list,
                Ok(list) => sources.frequent = list,
                Err(e) => self.note(app_id, "documented list", &e),
            }
        }
        sources
    }

    /// The answer to one request: from the cache when the write times are unchanged, else read and cached.
    pub fn answer(&mut self, req: &JumpRequest) -> Answer {
        let Some((app_id, stamp)) = self.find(&req.ids) else {
            return Answer {
                ticket: req.ticket,
                app_id: None,
                list: JumpList::default(),
            };
        };
        let sources = match self.cache.get(&app_id, stamp) {
            Some(hit) => hit,
            None => {
                let read = Arc::new(self.read(&app_id, stamp));
                self.cache.put(&app_id, stamp, read.clone());
                read
            }
        };
        let opts = Options {
            per_section: req.per_section,
            tracking: req.tracking,
        };
        let (aumid, image) = (req.aumid.as_deref(), req.image.as_deref());
        let list = sections::build(&sources, opts, &|tasks| (self.pick)(aumid, image, tasks));
        Answer {
            ticket: req.ticket,
            app_id: Some(app_id),
            list,
        }
    }

    /// Removes one item from the Recent and Frequent lists of `app_id` and drops its cache entry. A failure is a `warn`;
    /// the row comes back on the next open.
    pub fn remove(&mut self, app_id: &str, parsing_name: &str) -> bool {
        self.cache.remove(app_id);
        match self.source.remove(app_id, parsing_name) {
            Ok(found) => found,
            Err(e) => {
                self.note(app_id, "remove", &e);
                false
            }
        }
    }
}

/// The answers waiting for their menu, newest last.
#[derive(Debug, Default)]
pub struct Mailbox {
    answers: VecDeque<Answer>,
}

impl Mailbox {
    pub fn push(&mut self, answer: Answer) {
        if self.answers.len() >= MAILBOX {
            self.answers.pop_front();
        }
        self.answers.push_back(answer);
    }

    /// The answer of `ticket`, if it is here. Answers of older tickets are dropped (their menus have timed out or were
    /// replaced); newer ones stay.
    pub fn take(&mut self, ticket: u64) -> Option<Answer> {
        let found = self
            .answers
            .iter()
            .position(|a| a.ticket == ticket)
            .and_then(|at| self.answers.remove(at));
        self.answers.retain(|a| a.ticket > ticket);
        found
    }
}

enum Job {
    Request(JumpRequest),
    Remove {
        app_id: String,
        parsing_name: String,
    },
}

/// The `dbb-jump` thread. It ends after [`IDLE`] without a job, with its cache (the next right click reads the files
/// again); [`Worker::is_running`] says so and the owner starts another one.
pub struct Worker {
    jobs: Outbox<Job>,
    mailbox: Arc<Mutex<Mailbox>>,
}

/// A COM apartment (STA) for the life of the guard.
pub(super) struct Sta(bool);

impl Sta {
    pub(super) fn enter() -> Self {
        // SAFETY: a plain call, balanced by `CoUninitialize` in `drop` only when it succeeded.
        let ok = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) }
            .is_ok();
        Self(ok)
    }
}

impl Drop for Sta {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: balances the successful `CoInitializeEx` of `enter`.
            unsafe { CoUninitialize() };
        }
    }
}

impl Worker {
    /// Starts the thread. `notify(ticket)` runs on it after the answer is in the mailbox (post `WM_APP_JUMP` with the
    /// ticket in `wParam`). `None` when the thread cannot start (the menu then has no jump list).
    pub fn start(notify: impl Fn(u64) + Send + 'static, pick: PickNewWindow) -> Option<Self> {
        Self::spawn(notify, pick, IDLE)
    }

    /// [`Worker::start`] with the idle time `idle` (the tests use a short one).
    fn spawn(
        notify: impl Fn(u64) + Send + 'static,
        pick: PickNewWindow,
        idle: Duration,
    ) -> Option<Self> {
        let (jobs, inbox) = idle_inbox::channel::<Job>();
        let mailbox = Arc::new(Mutex::new(Mailbox::default()));
        let out = mailbox.clone();
        let spawned = std::thread::Builder::new()
            .name("dbb-jump".into())
            .spawn(move || {
                let _sta = Sta::enter();
                let mut engine = Engine::new(System, pick);
                // Parked on the channel between jobs; ends when the `Worker` is dropped or after the idle time.
                while let Some(job) = inbox.next(idle) {
                    match job {
                        Job::Request(req) => {
                            let answer = engine.answer(&req);
                            out.lock().unwrap_or_else(|e| e.into_inner()).push(answer);
                            notify(req.ticket);
                        }
                        Job::Remove {
                            app_id,
                            parsing_name,
                        } => {
                            engine.remove(&app_id, &parsing_name);
                        }
                    }
                }
            });
        if let Err(e) = spawned {
            log::warn!("jump lists: cannot start the worker thread: {e}");
            return None;
        }
        Some(Self { jobs, mailbox })
    }

    /// The thread still takes jobs (it ends after [`IDLE`] without one).
    pub fn is_running(&self) -> bool {
        self.jobs.is_running()
    }

    /// Asks for a jump list (at once at the right click, in parallel with the Start gate). `false`: the thread had
    /// ended, nothing was sent.
    pub fn request(&self, req: JumpRequest) -> bool {
        self.jobs.send(Job::Request(req)).is_ok()
    }

    /// Removes an item of `app_id` from its Recent and Frequent lists (the row is already gone from the menu). `false`:
    /// the thread had ended, nothing was sent.
    pub fn remove(&self, app_id: &str, parsing_name: &str) -> bool {
        let job = Job::Remove {
            app_id: app_id.to_owned(),
            parsing_name: parsing_name.to_owned(),
        };
        self.jobs.send(job).is_ok()
    }

    /// The answer of `ticket` when it is ready.
    pub fn take(&self, ticket: u64) -> Option<Answer> {
        self.mailbox
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take(ticket)
    }
}

#[cfg(test)]
mod tests;

//! Folder stacks on the dock (`docs/dock-extras.md` 4): what the dock does around the popover of `popover::stack`.
//!
//! ```text
//! session.rs   Session   one popover from the click to its end: asked, open, gone (pure)
//! known.rs     folder_of the stack's folder (a known folder is asked of the shell at each open)
//! worker.rs    Worker    the `dbb-stack` thread: one listing per request, `newest_counted`
//! mod.rs       Stacks    the UI-thread holder: the session, the worker, the folder's change watch
//! ```
//!
//! # Flow
//!
//! A click ([`Stacks::click`]) resolves the folder, keeps the [`Snapshot`](crate::popover::stack::Snapshot) the popover
//! opens with (the last list it had for the folder, or an empty grid) and asks the worker for a listing. The app opens the
//! popover on its next turn; the answer swaps in through [`stack::update`](crate::popover::stack::update), or, when it came
//! before the popover, becomes the snapshot. While the popover is open the folder's change notification is held
//! ([`Stacks::wait_handle`] is in the app's wait set); a signal arms `TIMER_STACK_SETTLE` (200 ms, restarted by later
//! signals: a download writes many times, but at most 1 s after the first one, `settle.rs`) and the timer asks for one
//! new listing. Closed, nothing runs: no watch, no timer, the worker parked.

mod known;
mod session;
mod settle;
mod worker;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use std::time::Instant;

use dbb_config::{Stack, StackSort};
use dbb_win::{dir_watch::DirWatch, folder_list::Sort};

use crate::msgs::{
    self,
    dock_extras::{TIMER_STACK_SETTLE, WM_APP_STACK},
};
use crate::popover::stack::{self, Contents, Listing, Snapshot};
pub use known::folder_of;
pub use session::Observed;
use session::{Delivery, Session};
use settle::Settle;
use worker::{Request, Worker};

/// Folders whose last listing is kept (names only), so the popover opens with something at once.
const KEPT_LISTS: usize = 16;

/// The order a stack's setting asks for.
fn sort_of(sort: StackSort) -> Sort {
    match sort {
        StackSort::Added => Sort::Added,
        StackSort::Modified => Sort::Modified,
        StackSort::Name => Sort::Name,
    }
}

/// What the popover shows of a worker's answer.
fn contents_of(result: Result<Listing, ()>) -> Contents {
    match result {
        Ok(listing) => Contents::Listed(listing),
        Err(()) => Contents::Unavailable,
    }
}

/// The folder stacks of the docks: at most one popover is open at a time.
#[derive(Default)]
pub struct Stacks {
    /// Started with the first popover.
    worker: Option<Worker>,
    session: Option<Session>,
    /// How the open stack lists its folder (listed again after a change).
    sort: Option<(Sort, usize)>,
    /// The last listing of each folder.
    last: HashMap<PathBuf, Listing>,
    /// The change notification of the open popover's folder.
    watch: Option<DirWatch>,
    /// The listing in flight; raised to end it early.
    cancel: Option<Arc<AtomicBool>>,
    ticket: u64,
    /// The first unanswered change of the folder, so a long download still refreshes.
    settle: Settle,
}

impl Stacks {
    /// A click on stack `index` (`entry`, labelled `name`; `items`: `dock.stack_items`): the popover is submitted with what
    /// is known and a listing is asked for. The caller asks the app to open the popover.
    pub fn click(&mut self, index: usize, entry: &Stack, name: &str, items: u32) {
        self.end();
        let folder = known::folder_of(entry);
        self.ticket += 1;
        let session = Session::new(
            index,
            folder.clone().unwrap_or_default(),
            name.to_owned(),
            self.ticket,
        );
        let contents = match &folder {
            None => Contents::Unavailable,
            Some(f) => self
                .last
                .get(f)
                .map_or(Contents::Pending, |l| Contents::Listed(l.clone())),
        };
        stack::submit(Snapshot {
            name: name.to_owned(),
            folder: session.folder.clone(),
            contents,
        });
        self.sort = Some((sort_of(entry.sort), items as usize));
        self.session = Some(session);
        if folder.is_some() {
            self.list();
        }
    }

    /// Asks the worker for a listing of the open stack's folder; the one in flight is cancelled.
    fn list(&mut self) {
        let (Some(session), Some((sort, items))) = (&mut self.session, self.sort) else {
            return;
        };
        if let Some(old) = self.cancel.take() {
            old.store(true, Ordering::Relaxed);
        }
        self.ticket += 1;
        session.relist(self.ticket);
        let cancel = Arc::new(AtomicBool::new(false));
        self.cancel = Some(cancel.clone());
        let request = Request {
            ticket: self.ticket,
            folder: session.folder.clone(),
            sort,
            items,
            cancel,
        };
        self.send(request);
    }

    /// Sends the request to the worker, started with the first one and again after its idle exit (the answers the old
    /// one left stay readable until it is replaced). A thread that ended between the check and the send is replaced once.
    fn send(&mut self, request: Request) {
        self.send_with(request, &mut || {
            Worker::start(|| {
                msgs::post(WM_APP_STACK, 0, 0);
            })
        });
    }

    /// [`Stacks::send`] with the way a thread is started (the tests start one with a short idle time).
    fn send_with(&mut self, mut request: Request, start: &mut dyn FnMut() -> Option<Worker>) {
        for _ in 0..2 {
            if self.worker.as_ref().is_none_or(|w| !w.is_running()) {
                self.worker = start();
            }
            let Some(worker) = &self.worker else { return };
            match worker.send(request) {
                Ok(()) => return,
                Err(back) => request = back,
            }
        }
    }

    /// Keeps the last listing of `folder` (bounded: past [`KEPT_LISTS`] folders the old ones go).
    fn remember(&mut self, folder: PathBuf, listing: Listing) {
        if self.last.len() >= KEPT_LISTS && !self.last.contains_key(&folder) {
            self.last.clear();
        }
        self.last.insert(folder, listing);
    }

    /// `WM_APP_STACK`: takes the worker's answers to the popover.
    pub fn on_answers(&mut self) {
        let answers = self.worker.as_ref().map(Worker::take).unwrap_or_default();
        for answer in answers {
            if let Ok(listing) = &answer.result {
                self.remember(answer.folder.clone(), listing.clone());
            }
            let Some(session) = &self.session else {
                continue;
            };
            match session.deliver(answer.ticket, stack::is_open()) {
                Delivery::Update => stack::update(contents_of(answer.result)),
                Delivery::Resubmit => stack::submit(Snapshot {
                    name: session.name.clone(),
                    folder: session.folder.clone(),
                    contents: contents_of(answer.result),
                }),
                Delivery::Drop => {}
            }
        }
    }

    /// Looks at the popover (`attempted`: the app has just tried to open it). The folder is watched from the moment it is up
    /// and let go when it is gone; the caller releases the dock's hold on [`Observed::Closed`].
    pub fn observe(&mut self, attempted: bool) -> Observed {
        let Some(session) = &mut self.session else {
            return Observed::Same;
        };
        let seen = session.observe(stack::is_open(), attempted);
        match seen {
            Observed::Opened => self.watch_folder(),
            Observed::Closed => self.end(),
            Observed::Same => {}
        }
        seen
    }

    fn watch_folder(&mut self) {
        let Some(session) = self.session.as_ref().filter(|s| s.watches()) else {
            return;
        };
        if session.folder.as_os_str().is_empty() {
            return;
        }
        match DirWatch::open(&session.folder) {
            Ok(w) => self.watch = Some(w),
            // No live update while open; the next open lists again (`docs/dock-extras.md` 4.8).
            Err(e) => log::warn!("folder stack: no live update: {e}"),
        }
    }

    /// The handle of the change notification, `Some` only while a popover is open (the app's wait set).
    pub fn wait_handle(&self) -> Option<isize> {
        self.watch.as_ref().map(|w| w.handle().0 as isize)
    }

    /// The change notification signalled: it is armed again and the settle timer (re)starts.
    pub fn on_change(&mut self) {
        let Some(watch) = &self.watch else { return };
        if let Err(e) = watch.rearm() {
            log::warn!("folder stack: {e}; no more live updates");
            self.watch = None;
            return;
        }
        let wait = self.settle.changed(Instant::now());
        msgs::set_timer(TIMER_STACK_SETTLE, wait);
    }

    /// `TIMER_STACK_SETTLE`: one new listing of the open stack.
    pub fn on_timer(&mut self) {
        msgs::kill_timer(TIMER_STACK_SETTLE);
        self.settle.clear();
        if self.watch.is_some() {
            self.list();
        }
    }

    /// Nothing of the popover is held: no watch, no timer, no listing in flight.
    fn end(&mut self) {
        self.session = None;
        self.sort = None;
        self.settle.clear();
        if self.watch.take().is_some() {
            msgs::kill_timer(TIMER_STACK_SETTLE);
        }
        if let Some(old) = self.cancel.take() {
            old.store(true, Ordering::Relaxed);
        }
    }
}

#[cfg(test)]
mod tests;

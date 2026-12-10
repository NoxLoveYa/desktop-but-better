//! The `dbb-recycle` worker (`docs/dock-extras.md` 2.3, 5.3, 5.4): an STA thread that reads the bin's state and runs the
//! delete and the empty, so nothing of it waits on the UI thread. It parks on its channel (no timer, no watch). Every
//! result goes to a small queue before the owner is told (`WM_APP_BIN`); a delete or an empty ends with one query, so the
//! icon follows our own operations without waiting for the shell's notification.

use std::{
    collections::VecDeque,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc, Mutex,
    },
};

use dbb_win::recycle_bin::{self, BinIcons, BinState, RecycleOutcome};
use windows::Win32::{
    Foundation::HWND,
    System::Com::{
        CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE,
    },
};

/// What the owner asks for.
#[derive(Debug)]
pub enum Job {
    Query,
    /// Move the files to the bin (Windows' own dialogs, owned by the window `owner`).
    Recycle {
        owner: isize,
        paths: Vec<PathBuf>,
    },
    /// Empty the bins with Windows' own confirmation (owned by `owner`).
    Empty {
        owner: isize,
    },
}

/// What comes back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    /// Where the two icons of the bin live (read once, before the first query).
    Icons(BinIcons),
    /// A query's answer; the error is logged by the worker.
    State(Result<BinState, ()>),
}

/// The events waiting for the owner. Shared with the thread.
type Queue = Arc<Mutex<VecDeque<Event>>>;

/// The worker thread.
pub struct Worker {
    jobs: mpsc::Sender<Job>,
    events: Queue,
}

/// A COM apartment (STA) for the life of the guard.
pub(super) struct Sta(bool);

impl Sta {
    pub(super) fn enter() -> Self {
        // SAFETY: a plain call, balanced by `CoUninitialize` in `drop` only when it succeeded.
        Self(
            unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) }
                .is_ok(),
        )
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
    /// Starts the thread; `notify` runs on it after an event is queued (post `WM_APP_BIN`). `None` when the thread cannot
    /// start (the bin then keeps the icon it has).
    pub fn start(notify: impl Fn() + Send + 'static) -> Option<Self> {
        let (jobs, inbox) = mpsc::channel::<Job>();
        let events: Queue = Arc::default();
        let out = events.clone();
        let spawned = std::thread::Builder::new()
            .name("dbb-recycle".into())
            .spawn(move || {
                let _sta = Sta::enter();
                let push = |e: Event| {
                    out.lock().unwrap_or_else(|p| p.into_inner()).push_back(e);
                    notify();
                };
                push(Event::Icons(recycle_bin::default_icons()));
                // Parked on the channel between jobs; ends when the `Worker` is dropped.
                while let Ok(job) = inbox.recv() {
                    run(job, &push);
                }
            });
        if let Err(e) = spawned {
            log::warn!("recycle bin: cannot start the worker thread: {e}");
            return None;
        }
        Some(Self { jobs, events })
    }

    pub fn send(&self, job: Job) {
        // A thread that ended (it never does before the worker is dropped) leaves nothing to tell.
        let _ = self.jobs.send(job);
    }

    /// Takes the queued events, oldest first.
    pub fn take(&self) -> Vec<Event> {
        self.events
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .drain(..)
            .collect()
    }
}

/// One job. The text of a failure holds counts and codes, never a path (`docs/dock-extras.md` C5).
fn run(job: Job, push: &impl Fn(Event)) {
    match job {
        Job::Query => push(Event::State(query())),
        Job::Recycle { owner, paths } => {
            recycle_paths(owner, &paths);
            push(Event::State(query()));
        }
        Job::Empty { owner } => {
            if let Err(e) = recycle_bin::empty(HWND(owner as *mut _)) {
                log::warn!("recycle bin: empty: {e}");
            }
            push(Event::State(query()));
        }
    }
}

/// Moves `paths` to the bin with Windows' own dialogs (owned by `owner`) and logs how it ended, counts only. Runs on an
/// STA thread: the bin's worker and the [`super::Recycler`] share it.
pub(super) fn recycle_paths(owner: isize, paths: &[PathBuf]) {
    match recycle_bin::recycle(Some(HWND(owner as *mut _)), paths) {
        Ok(RecycleOutcome::Done) => {}
        Ok(RecycleOutcome::Aborted) => {
            log::info!("recycle bin: {} item(s): cancelled or skipped", paths.len())
        }
        Err(e) => log::warn!("recycle bin: {} item(s): {e}", paths.len()),
    }
}

/// A failed query is a `warn` once, then a `debug` (`docs/dock-extras.md` 5.5).
fn query() -> Result<BinState, ()> {
    static LOGGED: AtomicBool = AtomicBool::new(false);
    recycle_bin::query().map_err(|e| {
        if LOGGED.swap(true, Ordering::Relaxed) {
            log::debug!("recycle bin: {e}");
        } else {
            log::warn!("recycle bin: {e}");
        }
    })
}

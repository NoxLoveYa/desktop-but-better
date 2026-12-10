//! The `dbb-stack` worker (`docs/dock-extras.md` 2.3, 4.4): lists a folder off the UI thread. It uses file APIs only (no
//! COM), parks on its channel and posts `WM_APP_STACK` after each answer. A listing whose `cancel` flag went up (the
//! popover closed, a newer listing was asked for) ends at the next check and answers nothing.

use std::{
    collections::VecDeque,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc, Mutex,
    },
};

use dbb_win::folder_list::{self, ListError, Sort};

use crate::popover::stack::Listing;

/// One listing asked for.
pub struct Request {
    pub ticket: u64,
    pub folder: PathBuf,
    pub sort: Sort,
    /// How many items the grid shows (`dock.stack_items`).
    pub items: usize,
    pub cancel: Arc<AtomicBool>,
}

/// What comes back: the folder's newest items, or "Folder not available" (missing, denied, any other error).
pub struct Answer {
    pub ticket: u64,
    pub folder: PathBuf,
    pub result: Result<Listing, ()>,
}

/// Lists the folder of `req`; `None` when it was cancelled. A failure is a `debug` line without the path
/// (`docs/dock-extras.md` C5).
pub fn list(req: &Request) -> Option<Result<Listing, ()>> {
    match folder_list::newest_counted(&req.folder, req.items, req.sort, &req.cancel) {
        Ok((entries, total)) => Some(Ok(Listing {
            entries,
            total: Some(total),
        })),
        Err(ListError::Cancelled) => None,
        Err(e) => {
            log::debug!("folder stack: cannot list a folder: {e}");
            Some(Err(()))
        }
    }
}

/// The answers waiting for the UI thread.
type Mailbox = Arc<Mutex<VecDeque<Answer>>>;

/// The `dbb-stack` thread.
pub struct Worker {
    jobs: mpsc::Sender<Request>,
    answers: Mailbox,
}

impl Worker {
    /// Starts the thread; `notify` runs on it after an answer is queued (post `WM_APP_STACK`). `None` when the thread
    /// cannot start (the popover then shows what it has).
    pub fn start(notify: impl Fn() + Send + 'static) -> Option<Self> {
        let (jobs, inbox) = mpsc::channel::<Request>();
        let answers: Mailbox = Arc::default();
        let out = answers.clone();
        let spawned = std::thread::Builder::new()
            .name("dbb-stack".into())
            .spawn(move || {
                // Parked on the channel between listings; ends when the `Worker` is dropped.
                while let Ok(req) = inbox.recv() {
                    if req.cancel.load(Ordering::Relaxed) {
                        continue;
                    }
                    let Some(result) = list(&req) else { continue };
                    let answer = Answer {
                        ticket: req.ticket,
                        folder: req.folder,
                        result,
                    };
                    out.lock()
                        .unwrap_or_else(|p| p.into_inner())
                        .push_back(answer);
                    notify();
                }
            });
        if let Err(e) = spawned {
            log::warn!("folder stack: cannot start the worker thread: {e}");
            return None;
        }
        Some(Self { jobs, answers })
    }

    pub fn send(&self, req: Request) {
        let _ = self.jobs.send(req);
    }

    /// Takes the queued answers, oldest first.
    pub fn take(&self) -> Vec<Answer> {
        self.answers
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .drain(..)
            .collect()
    }
}

#[cfg(test)]
mod tests;

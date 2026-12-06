//! Titles read and not yet taken by the UI thread, and the one wake-up message that tells it to take them.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard};

use crate::apps::Hwnd;

pub(super) struct Mailbox {
    /// (window, title); an empty title says "no tab title".
    ready: Mutex<Vec<(Hwnd, String)>>,
    /// A wake-up message is on its way (posted and not yet taken). Set only by a post that succeeded.
    posted: AtomicBool,
}

impl Mailbox {
    pub(super) const fn new() -> Mailbox {
        Mailbox {
            ready: Mutex::new(Vec::new()),
            posted: AtomicBool::new(false),
        }
    }

    fn ready(&self) -> MutexGuard<'_, Vec<(Hwnd, String)>> {
        self.ready.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Queues a title and posts the wake-up message through `post` (it returns whether the post worked) unless one is
    /// already on its way. A failed post leaves the flag clear, so the next title tries again.
    pub(super) fn publish(&self, hwnd: Hwnd, title: String, post: impl FnOnce() -> bool) {
        self.ready().push((hwnd, title));
        if !self.posted.load(Ordering::Acquire) && post() {
            self.posted.store(true, Ordering::Release);
        }
    }

    /// Takes what the worker read. The flag is cleared first: a title queued after the take posts again, so none waits
    /// without a message.
    pub(super) fn take(&self) -> Vec<(Hwnd, String)> {
        self.posted.store(false, Ordering::Release);
        std::mem::take(&mut *self.ready())
    }
}

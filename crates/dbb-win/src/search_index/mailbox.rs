//! The files worker's inbox (pure): one slot for the waiting query, so the latest request wins, plus the release and
//! stop signals. The worker sleeps on a condvar; nothing polls.

use std::sync::{Condvar, Mutex, MutexGuard};

/// What the worker does next.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Work {
    /// Run this query and answer with its generation.
    Query { generation: u64, sql: String },
    /// Drop the open session (the panel closed).
    Release,
    /// End the thread.
    Stop,
}

#[derive(Default)]
struct State {
    pending: Option<(u64, String)>,
    /// The highest generation accepted for the life of the mailbox (a release keeps it: generations never restart, so
    /// an answer of an old panel session can never pass for a new one); an older request is dropped.
    latest: u64,
    release: bool,
    stop: bool,
}

#[derive(Default)]
pub(super) struct Mailbox {
    state: Mutex<State>,
    wake: Condvar,
}

impl Mailbox {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Replaces any waiting query. A request older than the latest one seen is dropped (it can only arrive late);
    /// a request after a release cancels the release, so the open session is reused.
    pub(super) fn post_query(&self, generation: u64, sql: String) {
        let mut s = self.lock();
        if generation < s.latest {
            return;
        }
        s.latest = generation;
        s.pending = Some((generation, sql));
        s.release = false;
        self.wake.notify_one();
    }

    /// Cancels the waiting query (nobody wants its answer) and asks for the session to be dropped. The generation
    /// floor stays.
    pub(super) fn post_release(&self) {
        let mut s = self.lock();
        s.pending = None;
        s.release = true;
        self.wake.notify_one();
    }

    pub(super) fn post_stop(&self) {
        self.lock().stop = true;
        self.wake.notify_one();
    }

    /// Blocks until there is work: stop first, then release, then the waiting query.
    pub(super) fn wait(&self) -> Work {
        let mut s = self.lock();
        loop {
            if s.stop {
                return Work::Stop;
            }
            if s.release {
                s.release = false;
                return Work::Release;
            }
            if let Some((generation, sql)) = s.pending.take() {
                return Work::Query { generation, sql };
            }
            s = self.wake.wait(s).unwrap_or_else(|e| e.into_inner());
        }
    }

    /// True when the answer to the query that just ran would be dropped anyway: a newer query waits, or the panel
    /// closed, or the index is ending.
    pub(super) fn superseded(&self) -> bool {
        let s = self.lock();
        s.pending.is_some() || s.release || s.stop
    }
}

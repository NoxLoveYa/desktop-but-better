//! The files section's debounce and its answers (§4.2, §8.5).
//!
//! The generation counter lives for the process and never restarts: a request or an answer of an earlier panel
//! session can never pass for the current one. A session accepts exactly the answer to the last request it made;
//! after the query changes it accepts none until the next request goes out.
//!
//! The files worker always answers, even with an empty list, and that answer ends the wait. As a safety net for a
//! worker that died or hung, a request with no answer after `FILES_ANSWER_TIMEOUT_MS` stops the wait too (the
//! session's timer drives it); an answer that comes later still counts.

use std::sync::atomic::{AtomicU64, Ordering};

use crate::catalog::Doc;
use crate::intent::Intent;

use super::{FILES_ANSWER_TIMEOUT_MS, FILES_DEBOUNCE_MS};

static GENERATION: AtomicU64 = AtomicU64::new(0);

fn next_generation() -> u64 {
    GENERATION.fetch_add(1, Ordering::Relaxed) + 1
}

/// The files state of one session.
#[derive(Clone, Debug, Default)]
pub(super) struct Files {
    hits: Vec<Doc>,
    /// The statement waiting for the typing pause to end.
    sql: Option<String>,
    due: Option<u64>,
    /// The generation of the request in flight.
    asked: Option<u64>,
    /// When the wait for the answer to `asked` ends.
    give_up: Option<u64>,
    /// A request is waiting or in flight: the Files section is on its way.
    waiting: bool,
}

impl Files {
    pub(super) fn hits(&self) -> &[Doc] {
        &self.hits
    }

    /// The next moment the files need the clock (the debounce's end or the answer's safety net), in the caller's
    /// clock.
    pub(super) fn due(&self) -> Option<u64> {
        [self.due, self.give_up].into_iter().flatten().min()
    }

    pub(super) fn waiting(&self) -> bool {
        self.waiting
    }

    /// The query changed or files are off: forget hits, wait and any request in flight.
    pub(super) fn reset(&mut self) {
        *self = Files::default();
    }

    /// A new query: ask for `sql` once the pause is over.
    pub(super) fn schedule(&mut self, sql: String, now_ms: u64) {
        self.sql = Some(sql);
        self.due = Some(now_ms.saturating_add(FILES_DEBOUNCE_MS));
        self.waiting = true;
    }

    /// The request to send when the pause is over, with a new generation.
    pub(super) fn fire(&mut self, now_ms: u64) -> Option<Intent> {
        if self.due? > now_ms {
            return None;
        }
        let sql = self.sql.take()?;
        let generation = next_generation();
        self.due = None;
        self.asked = Some(generation);
        self.give_up = Some(now_ms.saturating_add(FILES_ANSWER_TIMEOUT_MS));
        Some(Intent::FileQuery { generation, sql })
    }

    /// The safety net: no answer in time, so the section is no longer on its way. The generation stays asked: a late
    /// answer is still the right one.
    pub(super) fn expire(&mut self, now_ms: u64) {
        if self.give_up.is_some_and(|g| g <= now_ms) {
            self.give_up = None;
            self.waiting = false;
        }
    }

    /// An answer: kept only when it is for the request in flight. `true` when it was.
    pub(super) fn accept(&mut self, generation: u64, hits: Vec<Doc>) -> bool {
        if self.asked != Some(generation) {
            return false;
        }
        self.asked = None;
        self.give_up = None;
        self.waiting = false;
        self.hits = hits;
        true
    }
}

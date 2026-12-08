//! The files section's debounce and its answers (§4.2, §8.5).
//!
//! The generation counter lives for the process and never restarts: a request or an answer of an earlier panel
//! session can never pass for the current one. A session accepts exactly the answer to the last request it made;
//! after the query changes it accepts none until the next request goes out.

use std::sync::atomic::{AtomicU64, Ordering};

use crate::catalog::Doc;
use crate::intent::Intent;

use super::FILES_DEBOUNCE_MS;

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
    /// A request is waiting or in flight: the Files section is on its way.
    waiting: bool,
}

impl Files {
    pub(super) fn hits(&self) -> &[Doc] {
        &self.hits
    }

    /// When the debounce ends, in the caller's clock.
    pub(super) fn due(&self) -> Option<u64> {
        self.due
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
        Some(Intent::FileQuery { generation, sql })
    }

    /// An answer: kept only when it is for the request in flight. `true` when it was.
    pub(super) fn accept(&mut self, generation: u64, hits: Vec<Doc>) -> bool {
        if self.asked != Some(generation) {
            return false;
        }
        self.asked = None;
        self.waiting = false;
        self.hits = hits;
        true
    }
}

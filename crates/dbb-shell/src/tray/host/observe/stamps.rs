//! The order of the two inputs of the host's model (pure).
//!
//! A call that reaches our window is a sent message, handled at once on the host's thread. A call explorer received is
//! reported to the observer, which posts a wake-up: it is handled later, possibly after a newer call of the same app that
//! reached us. An app that answers `TaskbarCreated` with `NIM_DELETE` (lands on explorer) then `NIM_ADD` (lands on us) must not
//! have its fresh icon deleted by the late report. So every call takes the next value of one process-wide counter when it
//! arrives (a direct call on entry, a reported one in the observer's window procedure), the host keeps the last direct stamp
//! per icon, and a report older than that is dropped.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};

use dbb_win::tray::table::IconKey;

/// Icons whose last direct call is remembered at most (the oldest is forgotten first).
pub const MAX_KEYS: usize = 256;

static CALLS: AtomicU64 = AtomicU64::new(0);

/// The next stamp: strictly greater than every one handed out before.
pub fn next_stamp() -> u64 {
    CALLS.fetch_add(1, Ordering::SeqCst) + 1
}

/// The stamp of the last direct call of each icon.
#[derive(Default)]
pub struct Stamps {
    last: HashMap<IconKey, u64>,
    /// Keys, oldest note first.
    order: VecDeque<IconKey>,
}

impl Stamps {
    /// A call for `key` reached our window with `stamp`.
    pub fn note_direct(&mut self, key: IconKey, stamp: u64) {
        if let Some(last) = self.last.get_mut(&key) {
            *last = (*last).max(stamp);
            self.order.retain(|k| *k != key);
            self.order.push_back(key);
            return;
        }
        while self.order.len() >= MAX_KEYS {
            if let Some(oldest) = self.order.pop_front() {
                self.last.remove(&oldest);
            }
        }
        self.order.push_back(key.clone());
        self.last.insert(key, stamp);
    }

    /// A report for `key` made with `stamp` is older than a call of the same icon that reached us: it describes a state that
    /// call replaced.
    pub fn is_stale(&self, key: &IconKey, stamp: u64) -> bool {
        self.last.get(key).is_some_and(|last| *last > stamp)
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.last.len()
    }
}

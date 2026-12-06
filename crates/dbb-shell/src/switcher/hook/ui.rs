//! What the UI writes and the hook reads, and what the hook counts: plain atomics, because the hook procedure must not
//! take a lock.

use std::sync::atomic::{AtomicU32, Ordering};

use super::super::keys::UiState;

static ACKED: AtomicU32 = AtomicU32::new(0);
static ENDED: AtomicU32 = AtomicU32::new(0);
/// The newest session any machine opened: a machine of a restarted thread numbers above it.
pub(super) static LAST_SESSION: AtomicU32 = AtomicU32::new(0);

/// The UI took session `session` (also an `Open` it ignored as too old).
pub fn ack(session: u32) {
    ACKED.store(session, Ordering::Release);
}

/// The UI closed session `session`, whatever the reason (a switch, a cancel, a click, focus lost).
pub fn end(session: u32) {
    ENDED.store(session, Ordering::Release);
}

pub(super) fn ui_state() -> UiState {
    UiState {
        acked: ACKED.load(Ordering::Acquire),
        ended: ENDED.load(Ordering::Acquire),
    }
}

/// What the hook did since the process started (read by the thread's end log).
pub(super) struct Counters {
    pub events: AtomicU32,
    pub swallowed: AtomicU32,
    pub posts: AtomicU32,
    pub post_failures: AtomicU32,
    /// Mask keys sent, and the ones `SendInput` did not take.
    pub masks: AtomicU32,
    pub mask_failures: AtomicU32,
    pub reinstalls: AtomicU32,
}

pub(super) static COUNTERS: Counters = Counters {
    events: AtomicU32::new(0),
    swallowed: AtomicU32::new(0),
    posts: AtomicU32::new(0),
    post_failures: AtomicU32::new(0),
    masks: AtomicU32::new(0),
    mask_failures: AtomicU32::new(0),
    reinstalls: AtomicU32::new(0),
};

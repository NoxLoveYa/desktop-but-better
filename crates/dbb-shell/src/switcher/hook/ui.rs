//! What the UI writes and the hook reads, and what the hook counts: plain atomics, because the hook procedure must not
//! take a lock.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use super::super::keys::UiState;

static ACKED: AtomicU32 = AtomicU32::new(0);
static ENDED: AtomicU32 = AtomicU32::new(0);
/// The front window is a fullscreen app (the UI's judgement, `app::switch::front_fullscreen`). The hook sends no key
/// while it is set, unless [`KEYS_IN_FULLSCREEN`].
static FRONT_FULLSCREEN: AtomicBool = AtomicBool::new(false);
/// `switcher.in_fullscreen` is on: the owner accepts that the game's anti-cheat sees the unassigned key the switcher sends
/// over a fullscreen app (the hook's mask key, and the UI's keys that let the overlay and the switch take the foreground).
static KEYS_IN_FULLSCREEN: AtomicBool = AtomicBool::new(false);
/// The newest session over which the hook sent its mask key while a fullscreen app was in front (for the session's log
/// line).
static FS_MASK_SESSION: AtomicU32 = AtomicU32::new(0);

/// The UI judged the front window: a fullscreen app (`true`) or not.
pub fn set_front_fullscreen(fullscreen: bool) {
    FRONT_FULLSCREEN.store(fullscreen, Ordering::Relaxed);
}

pub(super) fn front_fullscreen() -> bool {
    FRONT_FULLSCREEN.load(Ordering::Relaxed)
}

/// `switcher.in_fullscreen`, as the key rules read it.
pub fn set_keys_in_fullscreen(on: bool) {
    KEYS_IN_FULLSCREEN.store(on, Ordering::Relaxed);
}

/// Keys may be sent over a fullscreen app (the setting is on).
pub fn keys_in_fullscreen() -> bool {
    KEYS_IN_FULLSCREEN.load(Ordering::Relaxed)
}

pub(super) fn note_fullscreen_mask(session: u32) {
    FS_MASK_SESSION.store(session, Ordering::Release);
}

/// The hook sent its mask key over a fullscreen app in `session`.
pub fn fullscreen_mask_in(session: u32) -> bool {
    session != 0 && FS_MASK_SESSION.load(Ordering::Acquire) == session
}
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

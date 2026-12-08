//! What the UI writes and the hook reads, and what the hook counts: plain atomics, because the hook procedure must not
//! take a lock.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use dbb_launcher::winkey::Facts;

use super::super::keys::UiState;

static ACKED: AtomicU32 = AtomicU32::new(0);
static ENDED: AtomicU32 = AtomicU32::new(0);
/// The front window is a fullscreen app (the UI's judgement, `app::switch::front_fullscreen`). The hook sends no key
/// while it is set, unless [`KEYS_IN_FULLSCREEN`].
static FRONT_FULLSCREEN: AtomicBool = AtomicBool::new(false);
/// `switcher.in_fullscreen` is on: the owner accepts that the game's anti-cheat sees the keyboard hook and the unassigned
/// key the hook sends over a fullscreen app (its menu mask key).
static KEYS_IN_FULLSCREEN: AtomicBool = AtomicBool::new(false);
/// `launcher.in_fullscreen` is on (with the launcher and its Win key): the Win machine runs over a fullscreen app, so the
/// replay of its type-ahead that the UI's `FLUSH` asks for is not dropped there (the keys go to the launcher's panel,
/// `launch::replay_drops`).
static LAUNCHER_IN_FULLSCREEN: AtomicBool = AtomicBool::new(false);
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

/// `launcher.in_fullscreen` as the UI decided it (the setting, with the launcher and its Win key on).
pub fn set_launcher_in_fullscreen(on: bool) {
    LAUNCHER_IN_FULLSCREEN.store(on, Ordering::Relaxed);
}

pub(super) fn launcher_in_fullscreen() -> bool {
    LAUNCHER_IN_FULLSCREEN.load(Ordering::Relaxed)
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

// --- the launcher's Win key machine (`docs/start-launcher.md` 2.2 to 2.9) ----------------------------------------------

/// The switcher machine runs in the procedure (the switcher wants the hook). The launcher alone may hold the hook too.
static SWITCHER_ACTIVE: AtomicBool = AtomicBool::new(false);
/// The Win machine takes Win taps and Ctrl+Esc (`active` of the spec, §2.4).
static LAUNCHER_ACTIVE: AtomicBool = AtomicBool::new(false);
/// The launcher's panel is open (a Win tap then closes it).
pub(super) static LAUNCHER_PANEL: AtomicBool = AtomicBool::new(false);
/// The last open number the UI took.
pub(super) static LAUNCHER_ACKED: AtomicU32 = AtomicU32::new(0);
/// The newest open number the Win machine produced: a machine of a restarted thread numbers above it.
pub(super) static LAST_OPEN: AtomicU32 = AtomicU32::new(0);
/// A mask key was sent for the Win press the machine took last (the diagnostic line of an open reads it).
static PRESS_MASKED: AtomicBool = AtomicBool::new(false);
/// The hook thread's id while it runs (0 otherwise): where [`flush_typeahead`] posts.
pub(super) static HOOK_TID: AtomicU32 = AtomicU32::new(0);

pub(in crate::switcher) fn set_switcher_active(on: bool) {
    SWITCHER_ACTIVE.store(on, Ordering::Release);
}

pub(super) fn switcher_active() -> bool {
    SWITCHER_ACTIVE.load(Ordering::Acquire)
}

/// The launcher is (not) active: the UI's judgement of `launcher.enabled && launcher.win_key && !locked && !front
/// fullscreen && !sticky keys`, which [`crate::switcher::Switcher`] computes and writes. The hook thread is told, so a
/// launcher that goes inactive gives back what it holds (a held type-ahead, the mouse hook).
pub fn set_launcher_active(on: bool) {
    if LAUNCHER_ACTIVE.swap(on, Ordering::AcqRel) != on {
        super::post_thread(HOOK_TID.load(Ordering::Acquire), super::MSG_SYNC, 0);
    }
}

pub(super) fn set_press_masked(masked: bool) {
    PRESS_MASKED.store(masked, Ordering::Release);
}

pub(super) fn press_masked() -> bool {
    PRESS_MASKED.load(Ordering::Acquire)
}

pub(super) fn launcher_active() -> bool {
    LAUNCHER_ACTIVE.load(Ordering::Acquire)
}

/// What the Win machine reads at every event.
pub(super) fn launcher_facts() -> Facts {
    Facts {
        active: launcher_active(),
        panel_open: LAUNCHER_PANEL.load(Ordering::Acquire),
        acked: LAUNCHER_ACKED.load(Ordering::Acquire),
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
    /// Launcher: commands posted and refused, type-ahead events replayed and lost, `FLUSH` messages handled.
    pub launcher_posts: AtomicU32,
    pub launcher_post_failures: AtomicU32,
    pub replayed: AtomicU32,
    pub lost: AtomicU32,
    pub flushes: AtomicU32,
}

pub(super) static COUNTERS: Counters = Counters {
    events: AtomicU32::new(0),
    swallowed: AtomicU32::new(0),
    posts: AtomicU32::new(0),
    post_failures: AtomicU32::new(0),
    masks: AtomicU32::new(0),
    mask_failures: AtomicU32::new(0),
    reinstalls: AtomicU32::new(0),
    launcher_posts: AtomicU32::new(0),
    launcher_post_failures: AtomicU32::new(0),
    replayed: AtomicU32::new(0),
    lost: AtomicU32::new(0),
    flushes: AtomicU32::new(0),
};

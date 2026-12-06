//! The one retry of a refused activation (docs/window-switching.md 3.7). The Alt+Tab overlay holds the foreground while it
//! switches; when the raise is refused anyway, the overlay closes and the raise is made once more from a one-shot timer
//! a few ms later, with the overlay gone and Alt's release long handled. Never twice, never after other input, never
//! polling: the timer is armed by the refusal and ends with the retry.

use std::cell::Cell;

use windows::Win32::{
    Foundation::HWND,
    UI::WindowsAndMessaging::{KillTimer, SetTimer},
};

use super::{front_root, hwnd, probe, zorder, Entitlement, MaskKey, Way};
use crate::apps::Hwnd;

/// The key of the retry: none. One pair per click or switch, and the first raise has used its chance.
pub const RETRY_KEY: Option<MaskKey> = None;

/// How long after the refusal the retry runs. A system timer fires on the 15.6 ms tick: this is at most about 40 ms.
pub const RETRY_MS: u32 = 25;

/// What the retry needs to know about the refused activation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pending {
    /// The window the user chose.
    pub target: Hwnd,
    /// The window that gets the foreground (its modal dialog, else the window).
    pub foreground_to: Hwnd,
    /// The tick of the gesture that entitled the activation ([`Entitlement::anchor`]): the click, Alt's release of the
    /// switcher, else the refusal. Input within the grace after it is that gesture itself (a key coming up).
    pub since: u32,
}

thread_local! {
    /// The retry that waits for its timer (UI thread). A newer refusal replaces it.
    static PENDING: Cell<Option<Pending>> = const { Cell::new(None) };
}

/// Whether a raise that went `failed` makes a retry: asked for, and never for the retry itself (at most one).
pub fn schedules(failed: bool, wanted: bool, is_retry: bool) -> bool {
    failed && wanted && !is_retry
}

/// Whether the user's input lets the retry run: the gesture that entitled the activation is still the last input, within
/// the grace the mouse and the keys need to settle after it (the same rule as the first raise, for the dock click and the
/// switcher alike: Alt's, Tab's and Shift's releases may come after the commit and are not "other input"). Any key, click
/// or mouse move well after it means the user is doing something else, and pulling a window in front of it would steal
/// the focus. `now`: `GetLastInputInfo`; unknown means no.
pub fn input_allows(p: &Pending, now: Option<u32>) -> bool {
    Entitlement::Click { at: p.since }.is_last_input(now)
}

/// Arms the one-shot timer for `pending`.
pub fn schedule(pending: Pending) {
    PENDING.with(|p| p.set(Some(pending)));
    let app = crate::msgs::app_hwnd();
    if app != 0 {
        // SAFETY: our own window and timer id; setting it again restarts it.
        unsafe {
            SetTimer(
                Some(HWND(app as *mut _)),
                crate::msgs::TIMER_ACTIVATE_RETRY,
                RETRY_MS,
                None,
            )
        };
    }
}

fn kill_timer() {
    let app = crate::msgs::app_hwnd();
    if app != 0 {
        // SAFETY: our own window and timer id; killing a timer that is not set is an error value.
        let _ = unsafe { KillTimer(Some(HWND(app as *mut _)), crate::msgs::TIMER_ACTIVATE_RETRY) };
    }
}

/// `WM_TIMER` of [`crate::msgs::TIMER_ACTIVATE_RETRY`]: the retry, once.
pub fn on_timer() {
    kill_timer();
    let Some(pending) = PENDING.with(Cell::take) else {
        return;
    };
    log::info!(
        "activate {:#x}: retry after the refusal: {}",
        pending.target,
        retry(pending)
    );
}

fn retry(p: Pending) -> String {
    let live = probe(p.target);
    if !live.usable() {
        return "the window is gone".into();
    }
    if front_root() == p.target && !live.minimized {
        return "already in front (the first call landed late)".into();
    }
    if !input_allows(&p, crate::apps::hook::last_input_tick()) {
        return "skipped: the user gave input since".into();
    }
    // The retry is the last attempt: it never schedules another, and it sends no key.
    let raise = crate::glass_window::raise_foreground_keyed(hwnd(p.foreground_to), true, RETRY_KEY);
    let mut way = raise.way;
    let mut detail = raise.describe();
    if way == Way::Failed {
        // Refused to the end (the plain raise, the attach to the target's thread, the retry): the window still comes to
        // the top of its monitor, without the foreground, unless that covers a fullscreen app in front there.
        let (z_way, z_detail) = zorder::fallback(p.target, p.foreground_to, live.minimized);
        detail.push_str(&format!("; {z_detail}"));
        way = z_way;
    }
    format!("{way:?}: {detail}")
}

#[cfg(test)]
mod tests;

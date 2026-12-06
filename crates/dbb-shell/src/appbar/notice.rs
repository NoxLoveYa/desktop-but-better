//! What a bar window tells explorer from its window procedure: `ABM_ACTIVATE` and `ABM_WINDOWPOSCHANGED`.
//!
//! Both are synchronous calls into explorer, and the procedure runs on the UI thread for every `SetWindowPos`, so:
//! - A bar that is not registered as an app bar (an overlay or auto-hide dock, a bar explorer refused, a bar not placed yet)
//!   tells explorer nothing: explorer has no registration to update. The registered windows are kept here, by handle,
//!   because the procedure cannot reach the `AppBar` (the state never leaves the app's turn, see `msgs`).
//! - A registered bar that moves (the dock's slide to another monitor moves the window on every frame) does not call
//!   explorer per move: each `WM_WINDOWPOSCHANGED` re-arms one timer on the bar window, and the one call goes out when no
//!   move came for [`POS_DEBOUNCE_MS`], i.e. when the slide ended.

use std::sync::{Mutex, MutexGuard};

use windows::Win32::{
    Foundation::HWND,
    UI::{
        Shell::{ABM_ACTIVATE, ABM_WINDOWPOSCHANGED},
        WindowsAndMessaging::{KillTimer, SetTimer},
    },
};

use super::{call, data, explorer_hung};
use crate::bar::{Edge, Rect};

/// The timer of the bar window that delays `ABM_WINDOWPOSCHANGED` (the window's own; no other timer runs on it).
pub const TIMER_POS: usize = 0xABB1;
/// How long the window must hold still before explorer is told it moved: longer than a frame of the slide, short enough
/// that explorer hears of a single move at once for every purpose it has for it.
pub const POS_DEBOUNCE_MS: u32 = 100;

/// The bar windows registered with explorer.
static REGISTERED: Mutex<Vec<isize>> = Mutex::new(Vec::new());

fn registered() -> MutexGuard<'static, Vec<isize>> {
    REGISTERED.lock().unwrap_or_else(|p| p.into_inner())
}

/// `hwnd` is (`on`) or is no longer registered as an app bar.
pub(super) fn set_registered(hwnd: isize, on: bool) {
    let mut held = registered();
    let at = held.iter().position(|h| *h == hwnd);
    match (on, at) {
        (true, None) => held.push(hwnd),
        (false, Some(i)) => {
            held.swap_remove(i);
        }
        _ => {}
    }
}

/// Whether `hwnd` is registered with explorer as an app bar.
pub fn is_registered(hwnd: isize) -> bool {
    registered().contains(&hwnd)
}

/// What `WM_WINDOWPOSCHANGED` of a bar window does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PosNotice {
    /// Not an app bar: explorer has nothing to update.
    Skip,
    /// Registered: tell explorer once the window has held still ([`POS_DEBOUNCE_MS`]).
    Later,
}

pub fn pos_notice(registered: bool) -> PosNotice {
    if registered {
        PosNotice::Later
    } else {
        PosNotice::Skip
    }
}

/// `ABM_ACTIVATE`, for the bar's `WM_ACTIVATE`.
pub fn activate(hwnd: HWND) {
    if is_registered(hwnd.0 as isize) {
        notify(ABM_ACTIVATE, hwnd);
    }
}

/// `WM_WINDOWPOSCHANGED` of a bar: arms (or moves back) the timer that sends `ABM_WINDOWPOSCHANGED` when the moves stop.
pub fn window_pos_changed(hwnd: HWND) {
    if pos_notice(is_registered(hwnd.0 as isize)) == PosNotice::Later {
        // SAFETY: a timer of the bar's own window; the same id replaces the one running.
        unsafe { SetTimer(Some(hwnd), TIMER_POS, POS_DEBOUNCE_MS, None) };
    }
}

/// `WM_TIMER` of [`TIMER_POS`]: the window held still, explorer hears of its place once.
pub fn pos_timer(hwnd: HWND) {
    // SAFETY: the timer of this window, killed so it fires once.
    let _ = unsafe { KillTimer(Some(hwnd), TIMER_POS) };
    if is_registered(hwnd.0 as isize) {
        notify(ABM_WINDOWPOSCHANGED, hwnd);
    }
}

fn notify(message: u32, hwnd: HWND) {
    if explorer_hung() {
        return;
    }
    let mut d = data(
        hwnd,
        Edge::Top,
        Rect {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        },
    );
    call(message, &mut d);
}

//! Timers, the posts to the app window and Start: the Win32 calls of the top bars.

use dbb_config::Settings;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{KillTimer, PostMessageW, SetTimer};

use super::{TIMER_CLOCK, TIMER_START};
use crate::bar::Rect;
use crate::clock;
use crate::msgs;
use crate::top_bar::system;

/// The system's tick count, wrapping (the double-click clock).
pub(super) fn tick_ms() -> u32 {
    // SAFETY: a plain call.
    unsafe { windows::Win32::System::SystemInformation::GetTickCount() }
}

pub(super) fn double_click_ms() -> u32 {
    // SAFETY: a plain call.
    unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetDoubleClickTime() }
}

// --- Start ------------------------------------------------------------------------------------------------------------

/// Opens Start for a click of the user (the top bar's Windows glyph, the dock's Start button): the post, and the check
/// after [`system::START_CHECK_MS`] that taps the Win key when it did not come up (`WM_TIMER` of [`TIMER_START`], which
/// [`owns_message`] routes to [`TopBars::on_message`] whether or not a top bar exists).
///
/// Every call first cancels the check of an earlier click (a double click, or a click after a right click), whatever
/// this one does; `monitor` is the dock's monitor (`None`: the primary taskbar).
pub fn open_start(monitor: Option<Rect>) {
    kill_timer(TIMER_START);
    if system::open_start_on(monitor) == system::StartOutcome::Posted {
        set_timer(TIMER_START, system::START_CHECK_MS);
    }
}

/// Whether Start is the foreground window (`dock::start_gate`).
pub fn start_is_front() -> bool {
    system::start_is_front()
}

/// Closes the open Start menu so a menu of the dock can open (the same post as [`open_start`], which toggles; no Win key,
/// and the check of an earlier Start click is cancelled). `false`: the post was refused.
pub fn close_start(monitor: Option<Rect>) -> bool {
    kill_timer(TIMER_START);
    system::close_start_on(monitor)
}

/// The dock Start button's right click: Win+X, after cancelling a pending Start check.
pub fn open_power_menu() {
    kill_timer(TIMER_START);
    system::open_power_menu();
}

// --- timers -----------------------------------------------------------------------------------------------------------

pub(super) fn set_timer(id: usize, ms: u32) {
    let app = msgs::app_hwnd();
    if app != 0 {
        // SAFETY: our own window; setting the same id again restarts the timer, which is what a one-shot re-arm wants.
        unsafe { SetTimer(Some(HWND(app as *mut _)), id, ms, None) };
    }
}

/// Posts `msg` to the app window from any thread (a worker, or a window procedure's relay).
pub(super) fn post_to_app(msg: u32, wp: usize) {
    let app = msgs::app_hwnd();
    if app != 0 {
        // SAFETY: a plain call; a window that is gone makes it fail, which is fine.
        let _ = unsafe { PostMessageW(Some(HWND(app as *mut _)), msg, WPARAM(wp), LPARAM(0)) };
    }
}

pub(super) fn kill_timer(id: usize) {
    let app = msgs::app_hwnd();
    if app != 0 {
        // SAFETY: our own window and timer id; killing a timer that does not exist is an error value only.
        let _ = unsafe { KillTimer(Some(HWND(app as *mut _)), id) };
    }
}

/// The next clock tick: just after the next minute (second) boundary.
pub(super) fn arm_clock(settings: &Settings) {
    set_timer(TIMER_CLOCK, clock::ms_until_next_tick_now(&settings.clock));
}

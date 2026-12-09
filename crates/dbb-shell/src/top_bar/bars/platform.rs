//! Timers, the posts to the app window and Start: the Win32 calls of the top bars.

use std::sync::atomic::{AtomicBool, Ordering};

use dbb_config::Settings;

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

/// `launcher.enabled`: a click on Start opens the dbb launcher. The app sets it with every settings apply
/// ([`set_launcher_start`]); a click runs inside an app handler, so it only posts ([`msgs::post_launcher_start`]).
static LAUNCHER_START: AtomicBool = AtomicBool::new(false);

/// The app tells whether Start clicks open the launcher (`launcher.enabled`).
pub fn set_launcher_start(on: bool) {
    LAUNCHER_START.store(on, Ordering::Release);
}

/// The press of the click being made was passed on by the launcher's panel, which that very press closed
/// ([`set_press_through`]). Only the app's input handler sets it, around the one click.
static PRESS_THROUGH: AtomicBool = AtomicBool::new(false);

/// The app tells whether the click now being made began as a press the panel passed on (`on`), or that no such click is
/// being made. A click on Start that began that way only closes the panel: it must not open it again.
pub fn set_press_through(on: bool) {
    PRESS_THROUGH.store(on, Ordering::Release);
}

/// Where a click on Start goes: the launcher (when it is on and the post to the app went out) or Windows' Start.
fn start_route(launcher_on: bool, posted: impl FnOnce() -> bool) -> bool {
    launcher_on && posted()
}

/// Is a click on Start already done by the press that closed the launcher's panel (`through`), so it does nothing more?
fn closed_by_the_press(launcher_on: bool, through: bool) -> bool {
    launcher_on && through
}

/// A click of the user on Start (the top bar's Windows glyph, the dock's Start button): opens (or, when it is open,
/// closes) the dbb launcher on `monitor` when `launcher.enabled`, else Windows' Start ([`open_windows_start`]). Every call
/// first cancels the check of an earlier click. A click whose press closed the launcher's panel already does nothing more
/// ([`set_press_through`]).
pub fn open_start(monitor: Option<Rect>) {
    kill_timer(TIMER_START);
    let on = LAUNCHER_START.load(Ordering::Acquire);
    if closed_by_the_press(on, PRESS_THROUGH.load(Ordering::Acquire)) {
        return;
    }
    if !start_route(on, || msgs::post_launcher_start(monitor)) {
        open_windows_start(monitor);
    }
}

/// Opens Windows' own Start: the post, and the check after [`system::START_CHECK_MS`] that taps the Win key when it did
/// not come up (`WM_TIMER` of [`TIMER_START`], which [`owns_message`] routes to [`TopBars::on_message`] whether or not a
/// top bar exists). The panel's "Windows Start" button calls it too.
///
/// Every call first cancels the check of an earlier click (a double click, or a click after a right click), whatever
/// this one does; `monitor` is the dock's monitor (`None`: the primary taskbar).
pub fn open_windows_start(monitor: Option<Rect>) {
    kill_timer(TIMER_START);
    if system::open_start_on(monitor) == system::StartOutcome::Posted {
        set_timer(TIMER_START, system::START_CHECK_MS);
    }
}

/// Whether Start is the foreground window (`dock::start_gate`).
pub fn start_is_front() -> bool {
    system::start_is_front()
}

/// The monitor (`HMONITOR` as an integer) Start is on while it is the foreground window.
pub fn start_monitor() -> Option<isize> {
    system::start_monitor()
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

// --- the mouse capture of a drag --------------------------------------------------------------------------------------

/// The input window `hwnd` takes the mouse capture (`on`) or gives it up: a drag on the media item's volume slider goes on
/// when the pointer leaves the bar. Only a capture that is ours is released.
pub(super) fn set_capture(hwnd: isize, on: bool) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetCapture, ReleaseCapture, SetCapture};
    let hwnd = HWND(hwnd as *mut _);
    // SAFETY: plain calls on a window of this thread; releasing is done only when this window holds the capture.
    unsafe {
        if on {
            SetCapture(hwnd);
        } else if GetCapture() == hwnd {
            let _ = ReleaseCapture();
        }
    }
}

// --- timers -----------------------------------------------------------------------------------------------------------

pub(super) use crate::msgs::{kill_timer, set_timer};

/// Posts `msg` to the app window from any thread (a worker, or a window procedure's relay).
pub(super) fn post_to_app(msg: u32, wp: usize) {
    msgs::post(msg, wp, 0);
}

#[cfg(test)]
mod tests;

/// The next clock tick: just after the next minute (second) boundary.
pub(super) fn arm_clock(settings: &Settings) {
    set_timer(TIMER_CLOCK, clock::ms_until_next_tick_now(&settings.clock));
}

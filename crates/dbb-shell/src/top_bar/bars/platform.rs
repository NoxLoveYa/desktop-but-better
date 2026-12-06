//! Timers, the posts to the app window and Start: the Win32 calls of the top bars.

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

/// The next clock tick: just after the next minute (second) boundary.
pub(super) fn arm_clock(settings: &Settings) {
    set_timer(TIMER_CLOCK, clock::ms_until_next_tick_now(&settings.clock));
}

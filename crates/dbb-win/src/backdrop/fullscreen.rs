//! Fullscreen detection: is an app covering the glass's monitor? If so the glass switches to
//! option B (DWM glass, no lens) and the mirror is suspended while the app runs.
//!
//! **Trigger: WinEvents, no polling.** A [`WinEventWatcher`] on a thread of its own: foreground
//! change, show / hide / destroy, minimise, cloak, move / size end, and the location change of the
//! window that is fullscreen or in the foreground. Anything else is dropped without a look.
//!
//! **Decision: a rectangle test on the foreground window**, not `SHQueryUserNotificationState`: that
//! call has no monitor parameter (a game on a second monitor reads busy and would switch the bar of
//! the first one for nothing) and answers per call, with no event to wait for. The rectangle test is
//! per monitor and instant: the foreground window is visible, not minimised, not cloaked, not one
//! of ours, not a shell window (desktop, taskbar), not a click-through overlay, has no title bar and
//! border (`WS_CAPTION`: a maximised normal window has them; a game, a video player and a browser
//! in F11 do not), and its frame bounds cover the whole monitor rectangle. Exclusive and borderless
//! fullscreen both pass it.

use std::ffi::c_void;

use windows::Win32::{
    Foundation::RECT,
    Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS},
    UI::WindowsAndMessaging::{
        GetForegroundWindow, GetWindowLongPtrW, IsIconic, GWL_EXSTYLE, GWL_STYLE, WS_CAPTION,
        WS_EX_LAYERED, WS_EX_TRANSPARENT,
    },
};

use super::{
    error::Result,
    fidelity::hwnd,
    geometry::Rect,
    win_events::{Event, Kind, WinEventWatcher},
    windows_set::{class_name, window_rect},
};
use crate::{
    clock::qpc_100ns,
    monitor::MonitorInfo,
    window::{is_cloaked, is_visible},
};

/// Classes of windows that are the shell, not an app: the desktop and the taskbars.
const SHELL_CLASSES: [&str; 5] = [
    "Progman",
    "WorkerW",
    "Shell_TrayWnd",
    "Shell_SecondaryTrayWnd",
    "XamlExplorerHostIslandWindow",
];

/// The rule: a window is a fullscreen app on a monitor when its frame bounds cover the whole
/// monitor and it has no caption and border (and is not a click-through overlay).
pub fn is_fullscreen_window(frame: Rect, monitor: Rect, style: u32, ex_style: u32) -> bool {
    let framed = style & WS_CAPTION.0 == WS_CAPTION.0;
    let click_through = ex_style & WS_EX_TRANSPARENT.0 != 0 && ex_style & WS_EX_LAYERED.0 != 0;
    frame.covers(&monitor) && !framed && !click_through
}

/// A fullscreen app found by [`current`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct App {
    /// The window (`HWND` as an integer).
    pub hwnd: isize,
    /// Its class name.
    pub class: String,
}

/// The visible frame of window `h`: `DWMWA_EXTENDED_FRAME_BOUNDS`, else `GetWindowRect`.
fn frame_bounds(h: isize) -> Option<Rect> {
    let mut r = RECT::default();
    // SAFETY: `r` is a live local and the size passed is that of a `RECT`, which is what the
    // attribute writes.
    let dwm = unsafe {
        DwmGetWindowAttribute(
            hwnd(h),
            DWMWA_EXTENDED_FRAME_BOUNDS,
            &mut r as *mut RECT as *mut c_void,
            std::mem::size_of::<RECT>() as u32,
        )
    };
    if dwm.is_err() {
        return window_rect(h);
    }
    Some(Rect {
        left: r.left,
        top: r.top,
        right: r.right,
        bottom: r.bottom,
    })
}

/// The fullscreen app on `monitor` now: the foreground window if it passes the rule. `ignore` are
/// windows of the bar (the glass, its input window, the mirror).
pub fn current(monitor: &MonitorInfo, ignore: &[isize]) -> Option<App> {
    // SAFETY: no preconditions.
    let fg = unsafe { GetForegroundWindow() };
    if fg.0.is_null() {
        return None;
    }
    let h = fg.0 as isize;
    if ignore.contains(&h) {
        return None;
    }
    // SAFETY: plain window queries on a handle that may have gone away (they then fail).
    let on_screen = is_visible(fg) && !unsafe { IsIconic(fg) }.as_bool();
    if !on_screen || is_cloaked(fg) {
        return None;
    }
    let class = class_name(h);
    if SHELL_CLASSES.contains(&class.as_str()) {
        return None;
    }
    let frame = frame_bounds(h)?;
    // SAFETY: as above.
    let (style, ex) = unsafe {
        (
            GetWindowLongPtrW(fg, GWL_STYLE) as u32,
            GetWindowLongPtrW(fg, GWL_EXSTYLE) as u32,
        )
    };
    is_fullscreen_window(frame, Rect::of_monitor(monitor), style, ex).then_some(App { hwnd: h, class })
}

/// True for the events that can change the answer. A location change only counts for the window
/// that is fullscreen or in the foreground.
fn relevant(kind: Kind, hwnd_of_event: isize, candidate: Option<isize>) -> bool {
    match kind {
        Kind::Location => {
            // SAFETY: no preconditions.
            candidate == Some(hwnd_of_event)
                || unsafe { GetForegroundWindow() }.0 as isize == hwnd_of_event
        }
        Kind::Reorder => false,
        _ => true,
    }
}

/// A change between "no fullscreen app" and "a fullscreen app".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FullscreenChange {
    /// True: an app now covers the monitor.
    pub on: bool,
    /// When the watcher decided, in [`clock::qpc_100ns`](crate::clock::qpc_100ns) units.
    pub at: i64,
}

/// Owns the hook thread; dropping it unhooks and joins.
pub struct FullscreenWatcher {
    _watcher: WinEventWatcher,
}

impl FullscreenWatcher {
    /// Starts watching `monitor`; each change is passed to `on_change`, on the watcher's thread
    /// (post it to the UI thread there). The state at start is not reported as a change: the
    /// caller asks [`current`] for it. `ignore` are windows of the bar.
    pub fn start(
        monitor: MonitorInfo,
        ignore: Vec<isize>,
        on_change: impl Fn(FullscreenChange) + Send + 'static,
    ) -> Result<Self> {
        let watcher = WinEventWatcher::start(move || {
            let mut state: Option<isize> = current(&monitor, &ignore).map(|a| a.hwnd);
            Ok(move |event: Event| {
                let Event::Window { kind, hwnd: h } = event else {
                    return;
                };
                if !relevant(kind, h, state) {
                    return;
                }
                let now = current(&monitor, &ignore).map(|a| a.hwnd);
                let changed = now.is_some() != state.is_some();
                state = now;
                if changed {
                    on_change(FullscreenChange {
                        on: now.is_some(),
                        at: qpc_100ns(),
                    });
                }
            })
        })?;
        Ok(Self { _watcher: watcher })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::UI::WindowsAndMessaging::{WS_MAXIMIZE, WS_OVERLAPPEDWINDOW, WS_POPUP};

    fn r(l: i32, t: i32, rr: i32, b: i32) -> Rect {
        Rect {
            left: l,
            top: t,
            right: rr,
            bottom: b,
        }
    }

    const MON: Rect = Rect {
        left: 0,
        top: 0,
        right: 2560,
        bottom: 1440,
    };

    #[test]
    fn a_borderless_window_over_the_monitor_is_fullscreen() {
        assert!(is_fullscreen_window(r(0, 0, 2560, 1440), MON, WS_POPUP.0, 0));
        // A frame a little bigger than the monitor still covers it.
        assert!(is_fullscreen_window(r(-1, -1, 2561, 1441), MON, WS_POPUP.0, 0));
    }

    #[test]
    fn a_maximised_framed_window_is_not() {
        // The maximised window with its invisible borders covers the monitor but has a caption.
        assert!(!is_fullscreen_window(
            r(-8, -8, 2568, 1448),
            MON,
            WS_OVERLAPPEDWINDOW.0 | WS_MAXIMIZE.0,
            0
        ));
    }

    #[test]
    fn a_window_that_stops_short_or_is_on_another_monitor_is_not() {
        assert!(!is_fullscreen_window(r(0, 0, 2560, 1400), MON, WS_POPUP.0, 0));
        assert!(!is_fullscreen_window(r(-2560, 0, 0, 1440), MON, WS_POPUP.0, 0));
        assert!(!is_fullscreen_window(r(100, 100, 2400, 1300), MON, WS_POPUP.0, 0));
    }

    #[test]
    fn a_click_through_overlay_is_not() {
        assert!(!is_fullscreen_window(
            r(0, 0, 2560, 1440),
            MON,
            WS_POPUP.0,
            WS_EX_LAYERED.0 | WS_EX_TRANSPARENT.0
        ));
        // Layered alone (a game with a layered window) still counts.
        assert!(is_fullscreen_window(r(0, 0, 2560, 1440), MON, WS_POPUP.0, WS_EX_LAYERED.0));
    }

    #[test]
    fn only_the_foreground_or_the_fullscreen_window_reports_a_move() {
        assert!(relevant(Kind::Foreground, 1, None));
        assert!(relevant(Kind::Hide, 1, Some(2)));
        assert!(!relevant(Kind::Reorder, 1, None));
        assert!(relevant(Kind::Location, 7, Some(7)));
        // 0x1 is no foreground window in this process and not the candidate.
        assert!(!relevant(Kind::Location, 1, Some(2)));
    }
}

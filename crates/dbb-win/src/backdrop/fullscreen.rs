//! Fullscreen detection: is an app covering the glass's monitor? If so the glass switches to
//! option B (DWM glass, no lens) and the mirror is suspended while the app runs.
//!
//! **Trigger: WinEvents, no polling.** A [`WinEventWatcher`] on a thread of its own ([`Scope::Foreground`]):
//! the foreground change from everywhere, and show / hide / destroy, minimise, cloak and location change
//! from the thread of the foreground window only, for the window that is fullscreen or in the foreground.
//! Anything else is dropped without a look.
//!
//! **Decision: a rectangle test on the foreground window**, not `SHQueryUserNotificationState`: that
//! call has no monitor parameter (a game on a second monitor reads busy and would switch the bar of
//! the first one for nothing) and answers per call, with no event to wait for. The rectangle test is
//! per monitor and instant: the foreground window is visible, not minimised, not cloaked, not one
//! of ours, not a shell window (desktop, taskbar), not a click-through overlay, has no title bar and
//! border (`WS_CAPTION`: a maximised normal window has them; a game, a video player and a browser
//! in F11 do not), and its frame bounds cover the whole monitor rectangle. Exclusive and borderless
//! fullscreen both pass it.

use windows::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, GetWindowLongPtrW, IsIconic, GWL_EXSTYLE, GWL_STYLE, WS_CAPTION,
    WS_EX_LAYERED, WS_EX_TRANSPARENT,
};

use super::{
    error::Result,
    geometry::Rect,
    win_events::{Event, Kind, Scope, WinEventWatcher},
    windows_set::{class_name, frame_bounds, window_rect},
};
use crate::{
    clock::qpc_100ns,
    monitor::MonitorInfo,
    window::{is_cloaked, is_visible},
};

/// Classes of windows that are the shell, not an app: the desktop, the taskbars and the hosts of Start, Search, the quick
/// settings, the input switcher and the overflow. A top-level `Windows.UI.Core.CoreWindow` is a shell host too (a UWP
/// app's one is a child of its `ApplicationFrameWindow`). Shared by the fullscreen rule and the dock's cover rule.
/// Names come from observed windows, not from a documented list: a missing one is a missed shell surface, not a crash.
const SHELL_CLASSES: [&str; 10] = [
    "Progman",
    "WorkerW",
    "Shell_TrayWnd",
    "Shell_SecondaryTrayWnd",
    "Windows.UI.Core.CoreWindow",
    "TopLevelWindowForOverflowXamlIsland",
    "NotifyIconOverflowWindow",
    "ControlCenterWindow",
    "Shell_InputSwitchTopLevelWindow",
    "ForegroundStaging",
];

/// Classes of the Alt+Tab and Task View hosts (shell windows too, see [`is_shell_class`]). Switching apps passes through
/// them: the focus is on a shell surface for a moment, but nothing is uncovered.
const TASK_SWITCHER_CLASSES: [&str; 3] = [
    "XamlExplorerHostIslandWindow",
    "MultitaskingViewFrame",
    "TaskSwitcherWnd",
];

/// Is `class` a window of the shell, not of an app?
pub fn is_shell_class(class: &str) -> bool {
    SHELL_CLASSES.contains(&class) || is_task_switcher_class(class)
}

/// Is `class` the host of Alt+Tab or Task View?
pub fn is_task_switcher_class(class: &str) -> bool {
    TASK_SWITCHER_CLASSES.contains(&class)
}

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
    if is_shell_class(&class) {
        return None;
    }
    let frame = frame_bounds(h).or_else(|| window_rect(h))?;
    // SAFETY: as above.
    let (style, ex) = unsafe {
        (
            GetWindowLongPtrW(fg, GWL_STYLE) as u32,
            GetWindowLongPtrW(fg, GWL_EXSTYLE) as u32,
        )
    };
    is_fullscreen_window(frame, Rect::of_monitor(monitor), style, ex)
        .then_some(App { hwnd: h, class })
}

/// True for the events that can change the answer: a foreground change, or any other change of the window
/// that is fullscreen or in the foreground (a child object of another window cannot change the rule).
fn relevant(kind: Kind, hwnd_of_event: isize, candidate: Option<isize>) -> bool {
    match kind {
        Kind::Foreground => true,
        Kind::Reorder => false,
        _ => {
            // SAFETY: no preconditions.
            candidate == Some(hwnd_of_event)
                || unsafe { GetForegroundWindow() }.0 as isize == hwnd_of_event
        }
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
        Self::start_many(vec![monitor], ignore, on_change, || {})
    }

    /// One watcher (one thread) for several monitors: `on_change` runs when the answer of any of them flips,
    /// with the new state of that monitor. `on_foreground` runs for every event that can change what the foreground
    /// window is or where it is (a foreground change, or its show, hide, minimise, cloak or the end of a move or
    /// resize), flip or not, on the watcher's thread: the dock's auto-hide rule reads the foreground window then.
    ///
    /// The hooks hear the foreground window alone ([`Scope::Foreground`]): the rule is about the foreground
    /// window, so a system-wide hook for show, hide, location and the rest only costs wake-ups.
    pub fn start_many(
        monitors: Vec<MonitorInfo>,
        ignore: Vec<isize>,
        on_change: impl Fn(FullscreenChange) + Send + 'static,
        on_foreground: impl Fn() + Send + 'static,
    ) -> Result<Self> {
        let watcher = WinEventWatcher::start_scoped(Scope::Foreground, move || {
            let mut states: Vec<Option<isize>> = monitors
                .iter()
                .map(|m| current(m, &ignore).map(|a| a.hwnd))
                .collect();
            Ok(move |event: Event| {
                let Event::Window { kind, hwnd: h, .. } = event else {
                    return;
                };
                // The fullscreen window of any monitor, or the foreground window, is the candidate of this event.
                if !states.iter().any(|s| relevant(kind, h, *s)) {
                    return;
                }
                // The start of a move or resize changes nothing: its end is what the dock waits for.
                if kind != Kind::MoveSizeStart {
                    on_foreground();
                }
                for (monitor, state) in monitors.iter().zip(states.iter_mut()) {
                    let now = current(monitor, &ignore).map(|a| a.hwnd);
                    let changed = now.is_some() != state.is_some();
                    *state = now;
                    if changed {
                        on_change(FullscreenChange {
                            on: now.is_some(),
                            at: qpc_100ns(),
                        });
                    }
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
    fn shell_classes_are_told_from_apps_and_the_task_switcher_from_the_rest_of_the_shell() {
        for c in [
            "Progman",
            "WorkerW",
            "Shell_TrayWnd",
            "Windows.UI.Core.CoreWindow",
            "ControlCenterWindow",
            "Shell_InputSwitchTopLevelWindow",
            "ForegroundStaging",
            "XamlExplorerHostIslandWindow",
            "MultitaskingViewFrame",
            "TaskSwitcherWnd",
        ] {
            assert!(is_shell_class(c), "{c}");
        }
        assert!(!is_shell_class("Chrome_WidgetWin_1") && !is_shell_class("ApplicationFrameWindow"));
        for c in [
            "XamlExplorerHostIslandWindow",
            "MultitaskingViewFrame",
            "TaskSwitcherWnd",
        ] {
            assert!(is_task_switcher_class(c), "{c}");
        }
        assert!(
            !is_task_switcher_class("Progman") && !is_task_switcher_class("ControlCenterWindow")
        );
    }

    #[test]
    fn a_borderless_window_over_the_monitor_is_fullscreen() {
        assert!(is_fullscreen_window(
            r(0, 0, 2560, 1440),
            MON,
            WS_POPUP.0,
            0
        ));
        // A frame a little bigger than the monitor still covers it.
        assert!(is_fullscreen_window(
            r(-1, -1, 2561, 1441),
            MON,
            WS_POPUP.0,
            0
        ));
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
        assert!(!is_fullscreen_window(
            r(0, 0, 2560, 1400),
            MON,
            WS_POPUP.0,
            0
        ));
        assert!(!is_fullscreen_window(
            r(-2560, 0, 0, 1440),
            MON,
            WS_POPUP.0,
            0
        ));
        assert!(!is_fullscreen_window(
            r(100, 100, 2400, 1300),
            MON,
            WS_POPUP.0,
            0
        ));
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
        assert!(is_fullscreen_window(
            r(0, 0, 2560, 1440),
            MON,
            WS_POPUP.0,
            WS_EX_LAYERED.0
        ));
    }

    #[test]
    fn only_the_foreground_or_the_fullscreen_window_reports_a_move() {
        assert!(relevant(Kind::Foreground, 1, None));
        // Another window's show or hide cannot change which window is in front.
        assert!(!relevant(Kind::Hide, 1, Some(2)));
        assert!(relevant(Kind::Hide, 2, Some(2)));
        assert!(!relevant(Kind::Reorder, 1, None));
        assert!(relevant(Kind::Location, 7, Some(7)));
        // 0x1 is no foreground window in this process and not the candidate.
        assert!(!relevant(Kind::Location, 1, Some(2)));
    }
}

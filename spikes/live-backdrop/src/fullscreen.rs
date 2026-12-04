//! Fullscreen detection (LB4): is an app covering the bar's monitor? If so the bar switches to
//! option B (see `app.rs`).
//!
//! **Trigger: WinEvents, no polling.** The same `SetWinEventHook` machinery as the thumbnail
//! tracker (`windows_set::WinEventWatcher`, out of context, a thread asleep in `GetMessageW`),
//! on a thread of its own: foreground change, show / hide / destroy, minimise, cloak, move / size
//! end, and the location change of the window that is fullscreen or in the foreground. Anything
//! else is dropped without a look.
//!
//! **Decision: a rectangle test on the foreground window**, not `SHQueryUserNotificationState`:
//!
//! * `SHQueryUserNotificationState` has no monitor parameter. On a desktop with a second monitor
//!   (the development machine has one) a game on monitor 2 reads `QUNS_BUSY` and would switch
//!   the bar of monitor 1 to option B for nothing. It also answers per call, with no event to wait
//!   for, so it would be polled. It is still queried at every transition and printed, as a
//!   cross-check.
//! * The rectangle test is per monitor and instant: the foreground window is visible, not
//!   minimised, not cloaked, not one of ours (the bar and its mirror), not a shell window
//!   (desktop, taskbar), not a click-through overlay, has no title bar and border (`WS_CAPTION`:
//!   a maximised normal window has them; a game, a video player and a browser in F11 do not),
//!   and its frame bounds (`DWMWA_EXTENDED_FRAME_BOUNDS`) cover the whole monitor rectangle.
//!   Exclusive and borderless fullscreen both pass it.

use std::ffi::c_void;

use windows::Win32::{
    Foundation::{HWND, RECT},
    Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS},
    UI::{
        Shell::SHQueryUserNotificationState,
        WindowsAndMessaging::{
            GetForegroundWindow, GetWindowLongPtrW, GetWindowRect, IsIconic, IsWindowVisible,
            GWL_EXSTYLE, GWL_STYLE, WS_CAPTION, WS_EX_LAYERED, WS_EX_TRANSPARENT,
        },
    },
};
use winit::event_loop::EventLoopProxy;

use crate::{
    shared::UserEvent,
    sys::win::{qpc_100ns, MonitorInfo},
    windows_set::{class_name, hwnd, is_cloaked, title, Event, Kind, Rect, WinEventWatcher},
};

/// Classes of windows that are the shell, not an app: the desktop and the taskbars.
const SHELL_CLASSES: [&str; 5] = [
    "Progman",
    "WorkerW",
    "Shell_TrayWnd",
    "Shell_SecondaryTrayWnd",
    "XamlExplorerHostIslandWindow",
];

/// The rule: a window is a fullscreen app on `monitor` when its frame bounds cover the whole
/// monitor and it has no caption and border (and is not a click-through overlay).
pub fn is_fullscreen_window(frame: Rect, monitor: Rect, style: u32, ex_style: u32) -> bool {
    let covers = frame.left <= monitor.left
        && frame.top <= monitor.top
        && frame.right >= monitor.right
        && frame.bottom >= monitor.bottom;
    let framed = style & WS_CAPTION.0 == WS_CAPTION.0;
    let click_through = ex_style & WS_EX_TRANSPARENT.0 != 0 && ex_style & WS_EX_LAYERED.0 != 0;
    covers && !framed && !click_through
}

/// The monitor as a rectangle.
pub fn monitor_rect(m: &MonitorInfo) -> Rect {
    Rect {
        left: m.x,
        top: m.y,
        right: m.x + m.w as i32,
        bottom: m.y + m.h as i32,
    }
}

/// A fullscreen app found by [`current`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct App {
    pub hwnd: isize,
    pub class: String,
    pub title: String,
}

fn frame_bounds(h: isize) -> Option<Rect> {
    let mut r = RECT::default();
    // SAFETY: `r` is a RECT of the size the attribute wants.
    let dwm = unsafe {
        DwmGetWindowAttribute(
            hwnd(h),
            DWMWA_EXTENDED_FRAME_BOUNDS,
            &mut r as *mut RECT as *mut c_void,
            std::mem::size_of::<RECT>() as u32,
        )
    };
    if dwm.is_err() {
        // SAFETY: as above.
        unsafe { GetWindowRect(HWND(h as *mut c_void), &mut r) }.ok()?;
    }
    Some(Rect {
        left: r.left,
        top: r.top,
        right: r.right,
        bottom: r.bottom,
    })
}

/// The fullscreen app on `monitor` now: the foreground window if it passes the rule. `ignore` are
/// windows of the bar (the glass, its input window).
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
    let on_screen = unsafe { IsWindowVisible(fg) }.as_bool() && !unsafe { IsIconic(fg) }.as_bool();
    if !on_screen || is_cloaked(h) {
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
    is_fullscreen_window(frame, monitor_rect(monitor), style, ex).then(|| App {
        hwnd: h,
        class,
        title: title(h),
    })
}

/// `SHQueryUserNotificationState` as text, for the log (a cross-check, not the decision).
pub fn shell_state() -> String {
    // SAFETY: no preconditions.
    match unsafe { SHQueryUserNotificationState() } {
        Ok(s) => match s.0 {
            1 => "QUNS_NOT_PRESENT".into(),
            2 => "QUNS_BUSY".into(),
            3 => "QUNS_RUNNING_D3D_FULL_SCREEN".into(),
            4 => "QUNS_PRESENTATION_MODE".into(),
            5 => "QUNS_ACCEPTS_NOTIFICATIONS".into(),
            6 => "QUNS_QUIET_TIME".into(),
            7 => "QUNS_APP".into(),
            n => format!("QUNS {n}"),
        },
        Err(e) => format!("unavailable ({e})"),
    }
}

/// True for the events that can change the answer. A location change only counts for the
/// window that is fullscreen or in the foreground.
fn relevant(kind: Kind, hwnd_of_event: isize, candidate: Option<isize>) -> bool {
    match kind {
        Kind::Location => {
            // SAFETY: no preconditions.
            candidate == Some(hwnd_of_event) || unsafe { GetForegroundWindow() }.0 as isize == hwnd_of_event
        }
        Kind::Reorder => false,
        _ => true,
    }
}

/// Owns the hook thread; dropping it unhooks and joins.
pub struct FullscreenWatcher {
    _watcher: WinEventWatcher,
}

impl FullscreenWatcher {
    /// Starts watching `monitor`; a change between "no fullscreen app" and "a fullscreen app" is
    /// sent to the event loop as [`UserEvent::Fullscreen`]. The state at start is not reported
    /// as a change: the caller asks [`current`] for it.
    pub fn start(
        monitor: MonitorInfo,
        ignore: Vec<isize>,
        proxy: EventLoopProxy<UserEvent>,
    ) -> Result<Self, String> {
        let watcher = WinEventWatcher::start(move || {
            let mut state: Option<isize> = current(&monitor, &ignore).map(|a| a.hwnd);
            Ok(move |event: Event| {
                let Event::Window { kind, hwnd: h, .. } = event else {
                    return;
                };
                if !relevant(kind, h, state) {
                    return;
                }
                let seen = current(&monitor, &ignore);
                let now = seen.as_ref().map(|a| a.hwnd);
                if now.is_some() == state.is_some() {
                    state = now;
                    return;
                }
                state = now;
                let at = qpc_100ns();
                match &seen {
                    Some(app) => println!(
                        "fullscreen: ENTER by 0x{:X} {} {:?} ({:?}); shell state {}",
                        app.hwnd,
                        app.class,
                        app.title.chars().take(32).collect::<String>(),
                        kind,
                        shell_state()
                    ),
                    None => println!("fullscreen: LEAVE ({kind:?}); shell state {}", shell_state()),
                }
                let _ = proxy.send_event(UserEvent::Fullscreen {
                    on: seen.is_some(),
                    at,
                });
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

    #[test]
    fn the_shell_state_has_a_name() {
        assert!(!shell_state().is_empty());
    }
}

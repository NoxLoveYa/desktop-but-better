//! The per-monitor fullscreen rule of docs/shell-design.md 4.4. The window test (covers the monitor, no caption, not
//! click-through, not a shell surface) is `dbb_win::backdrop::fullscreen`; the choice of the window is [`judge`]: **the
//! front window of each monitor** (the foreground window when it is on the monitor, else the window last active there, as
//! the auto-hiding dock reads it), so a game on one monitor stays fullscreen while the focus is on another. This module is
//! also the hysteresis around it ([`FullscreenState`], pure) and the watchers that wake the UI thread ([`Watchers`]).
//!
//! While a monitor runs a fullscreen app its bars drop out of topmost; leaving waits [`RESTORE_DELAY_MS`] before they
//! come back (LB4's note: a game that re-creates its window would flicker the bars otherwise). Start opening on the
//! monitor is the exception ([`FullscreenState::observe_start`]): its bars are topmost at once.

use std::time::{Duration, Instant};

use dbb_win::backdrop::{fullscreen, windows_set, FullscreenWatcher};
use windows::Win32::{
    Foundation::HWND,
    Graphics::Gdi::{GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST},
    System::Threading::GetCurrentProcessId,
    UI::WindowsAndMessaging::{
        GetForegroundWindow, GetWindowLongPtrW, GetWindowPlacement, GetWindowThreadProcessId,
        IsIconic, GWL_EXSTYLE, GWL_STYLE, WINDOWPLACEMENT,
    },
};

use crate::apps::Model;
use crate::bar::Rect;
use crate::dock::dodge;
use crate::monitors::MonitorDesc;
use crate::msgs;

/// A launcher or splash screen that re-creates its fullscreen window leaves gaps of 150 ms and more (the log of a game
/// launch showed bars flapping every half second for 8 s with 150 ms): the bars wait this long before they return.
pub const RESTORE_DELAY_MS: u32 = 500;

/// What the caller does with the bars of the monitor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    None,
    /// Drop out of topmost (`HWND_BOTTOM`).
    Hide,
    /// A fullscreen app left: arm the [`RESTORE_DELAY_MS`] timer.
    StartRestore,
    /// The app came back during the delay: the timer is not needed for this monitor.
    CancelRestore,
    /// The delay passed with no fullscreen app: topmost again.
    Restore,
}

/// Fullscreen state of one monitor.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FullscreenState {
    on: bool,
    restoring: bool,
    /// When the restore delay of this monitor ends (set by [`FullscreenState::arm`]; read only while `restoring`).
    restore_at: Option<Instant>,
}

/// Milliseconds until the first of `deadlines` (at least 1, 0 when one has passed); `None` for no deadline. One timer
/// serves every monitor: it is armed for the earliest ([`FullscreenState::restore_deadline`]).
pub fn next_restore_ms(deadlines: impl IntoIterator<Item = Instant>, now: Instant) -> Option<u32> {
    let first = deadlines.into_iter().min()?;
    // Rounded up: a timer that fires a fraction of a millisecond early would find the delay not over and arm again.
    let ms = first
        .saturating_duration_since(now)
        .as_micros()
        .div_ceil(1000)
        .min(u32::MAX as u128) as u32;
    Some(ms.max(1))
}

impl FullscreenState {
    /// [`Step::StartRestore`] was returned at `now`: the delay of this monitor ends [`RESTORE_DELAY_MS`] later, whatever
    /// the other monitors do meanwhile.
    pub fn arm(&mut self, now: Instant) {
        self.restore_at = Some(now + Duration::from_millis(RESTORE_DELAY_MS as u64));
    }

    /// When the delay ends, while this monitor waits for it.
    pub fn restore_deadline(&self) -> Option<Instant> {
        self.restoring.then_some(self.restore_at).flatten()
    }

    /// The delay of this monitor is over at `now` (a monitor that was never armed counts as over).
    pub fn delay_over(&self, now: Instant) -> bool {
        self.restoring && self.restore_at.is_none_or(|t| t <= now)
    }

    /// The bars are out of topmost (a fullscreen app runs, or left less than the delay ago).
    pub fn hidden(&self) -> bool {
        self.on
    }

    #[cfg(test)]
    fn restoring(&self) -> bool {
        self.restoring
    }

    /// A trigger fired (foreground change, `ABN_FULLSCREENAPP`, ...); `fullscreen_now` is the rule's answer.
    pub fn observe(&mut self, fullscreen_now: bool) -> Step {
        match (self.on, fullscreen_now) {
            (false, true) => {
                self.on = true;
                Step::Hide
            }
            (true, true) if self.restoring => {
                self.restoring = false;
                Step::CancelRestore
            }
            (true, false) if !self.restoring => {
                self.restoring = true;
                Step::StartRestore
            }
            _ => Step::None,
        }
    }

    /// [`FullscreenState::observe`] with `start_here`: Start is open on this monitor. A fullscreen app that Start pushed
    /// out of the way does not wait for the [`RESTORE_DELAY_MS`] delay: the bars are topmost at once ([`Step::Restore`]),
    /// so they show with Start over the game. Going back into fullscreen when Start closes is `observe(true)`, at once.
    pub fn observe_start(&mut self, fullscreen_now: bool, start_here: bool) -> Step {
        if start_here && !fullscreen_now && self.on {
            self.on = false;
            self.restoring = false;
            self.restore_at = None;
            return Step::Restore;
        }
        self.observe(fullscreen_now)
    }

    /// The restore timer fired; `fullscreen_now` is the rule's answer again.
    pub fn restore_due(&mut self, fullscreen_now: bool) -> Step {
        if !self.restoring {
            return Step::None;
        }
        self.restoring = false;
        if fullscreen_now {
            return Step::None;
        }
        self.on = false;
        Step::Restore
    }
}

/// A window as the rule reads it: where it is and how it is styled.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Candidate {
    /// Its extended frame bounds.
    pub frame: Rect,
    pub style: u32,
    pub ex_style: u32,
}

/// The foreground window as far as the rule is concerned.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Focus {
    /// It says nothing about any monitor: no foreground window for a moment, a window of ours (a bar, a menu, a popover),
    /// the Alt+Tab or Task View host, or a window that is gone. Every monitor keeps its own front window.
    Keep,
    /// No app window has the focus: the desktop or the taskbar, a minimised, hidden or cloaked window. Every monitor keeps
    /// its own front window.
    Clear,
    /// A shell surface that belongs to one monitor has the focus (Start, search, the quick settings, the input switcher,
    /// the tray overflow, see [`SURFACE_CLASSES`]): that monitor is not fullscreen while the surface is up, so its bars
    /// come back over the game; every other monitor keeps its own front window. The `HMONITOR` as an integer, like
    /// `MonitorDesc::handle`.
    Shell(isize),
    /// An app window has the focus.
    App(Candidate),
}

/// Classes of the shell surfaces that open on a monitor over the apps ([`Focus::Shell`]). The desktop and the taskbars
/// ("Progman", "WorkerW", "Shell_TrayWnd") are not among them: they stay [`Focus::Clear`].
const SURFACE_CLASSES: [&str; 5] = [
    "Windows.UI.Core.CoreWindow",
    "ControlCenterWindow",
    "TopLevelWindowForOverflowXamlIsland",
    "NotifyIconOverflowWindow",
    "Shell_InputSwitchTopLevelWindow",
];

/// Is `class` the class of a shell surface that opens on a monitor ([`SURFACE_CLASSES`])?
pub fn is_surface_class(class: &str) -> bool {
    SURFACE_CLASSES.contains(&class)
}

/// What a foreground shell surface says: [`Focus::Shell`] for its `monitor` while it is on the screen; a closed one
/// (cloaked, hidden or minimised) says nothing, like the desktop and the taskbars. Windows leaves the cloaked host of a
/// closed Start as the foreground window when the game it came from does not take the focus back, and that must not
/// un-fullscreen the game's monitor.
fn surface_focus(on_screen: bool, monitor: isize) -> Focus {
    if on_screen {
        Focus::Shell(monitor)
    } else {
        Focus::Clear
    }
}

/// Is `h` a shell surface that is closed: its window is still there (still the foreground window, for one) but cloaked?
/// The raise logs it (`front is a closed shell window (cloaked)`).
pub fn is_cloaked_surface(h: isize) -> bool {
    h != 0
        && is_surface_class(&windows_set::class_name(h))
        && dbb_win::window::is_cloaked(HWND(h as *mut _))
}

/// Does the window whose frame is `frame` sit on `monitor`? By its centre, so a fullscreen window whose frame is a pixel
/// larger than its monitor is not taken for a window of the next one.
fn is_on(frame: Rect, monitor: Rect) -> bool {
    let (x, y) = (
        (frame.left + frame.right) / 2,
        (frame.top + frame.bottom) / 2,
    );
    (monitor.left..monitor.right).contains(&x) && (monitor.top..monitor.bottom).contains(&y)
}

/// Is a fullscreen app on `monitor`? The rule is per monitor (docs/shell-design.md 4.4): the **front window of the
/// monitor** decides, as for the auto-hiding dock (`dock::dodge`). That is the foreground window when it is on the monitor,
/// else `front`, the last active app window there. So a game that covers a monitor stays fullscreen while the focus is on
/// another one (a click on a bar of the first monitor, our menu or popover, a window on the other monitor): its bars do
/// not come back over the game. `front` is read only when the focus does not decide.
///
/// `handle` is the monitor's `HMONITOR`, for [`Focus::Shell`]: a shell surface on this monitor says it is not fullscreen
/// (Start over a game brings the bars of that monitor back); on another monitor it says nothing.
///
/// A focused window that covers this monitor decides first, so one that spans two monitors makes both fullscreen; one
/// that does not cover it but is on it (by its centre) says it is not; a window of another monitor leaves it to `front`.
#[cfg(test)]
pub fn judge(
    focus: Focus,
    front: impl FnOnce() -> Option<Candidate>,
    monitor: Rect,
    handle: isize,
) -> bool {
    judge_by(focus, front, monitor, handle).is_some()
}

/// The window of a fullscreen verdict for the log line (`" (by ...)"`; nothing when there is none).
pub fn describe_verdict(by: Option<(Candidate, Source)>) -> String {
    by.map_or_else(String::new, |(c, source)| {
        format!(
            " (by the {} window: frame {},{},{},{}, style {:#x}, ex style {:#x})",
            match source {
                Source::Foreground => "foreground",
                Source::Front => "front",
            },
            c.frame.left,
            c.frame.top,
            c.frame.right,
            c.frame.bottom,
            c.style,
            c.ex_style
        )
    })
}

/// Which window a fullscreen verdict was made on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// The foreground window.
    Foreground,
    /// The front window of the monitor (the foreground is elsewhere).
    Front,
}

/// [`judge`] that also says which window made the monitor fullscreen (`None`: none did): the log names it, so a verdict that
/// surprises the owner can be traced to a window.
pub fn judge_by(
    focus: Focus,
    front: impl FnOnce() -> Option<Candidate>,
    monitor: Rect,
    handle: isize,
) -> Option<(Candidate, Source)> {
    let covers =
        |c: &Candidate| fullscreen::is_fullscreen_window(c.frame, monitor, c.style, c.ex_style);
    match focus {
        Focus::App(c) if covers(&c) => Some((c, Source::Foreground)),
        Focus::App(c) if is_on(c.frame, monitor) => None,
        Focus::Shell(h) if h == handle => None,
        _ => front().filter(covers).map(|c| (c, Source::Front)),
    }
}

/// `h` as the rule reads a window: an app window that is on the screen (visible, not minimised, not cloaked), not a shell
/// surface, with a frame.
fn candidate_of(h: isize) -> Option<Candidate> {
    let hwnd = HWND(h as *mut _);
    // SAFETY: plain window queries on a handle that may have gone away (they then fail).
    let on_screen = dbb_win::window::is_visible(hwnd)
        && !unsafe { IsIconic(hwnd) }.as_bool()
        && !dbb_win::window::is_cloaked(hwnd);
    if !on_screen || fullscreen::is_shell_class(&windows_set::class_name(h)) {
        return None;
    }
    let frame = windows_set::frame_bounds(h).or_else(|| windows_set::window_rect(h))?;
    // SAFETY: as above.
    let (style, ex_style) = unsafe {
        (
            GetWindowLongPtrW(hwnd, GWL_STYLE) as u32,
            GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32,
        )
    };
    Some(Candidate {
        frame,
        style,
        ex_style,
    })
}

/// Is `h` a fullscreen app on the monitor the system puts it on (the rule of [`judge`], for one window)? The raise
/// asks it of the foreground window: a fullscreen app's thread is never joined (docs/window-switching.md 3.3).
pub fn is_fullscreen_app(h: isize) -> bool {
    let Some(c) = candidate_of(h) else {
        return false;
    };
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: plain calls; `info` is a live local with its size set.
    let known = unsafe {
        let monitor = MonitorFromWindow(HWND(h as *mut _), MONITOR_DEFAULTTONEAREST);
        !monitor.is_invalid() && GetMonitorInfoW(monitor, &mut info).as_bool()
    };
    let r = info.rcMonitor;
    known
        && fullscreen::is_fullscreen_window(
            c.frame,
            Rect {
                left: r.left,
                top: r.top,
                right: r.right,
                bottom: r.bottom,
            },
            c.style,
            c.ex_style,
        )
}

/// Would a minimised window with the restored frame `normal` (`GetWindowPlacement`, in workspace coordinates: only its size
/// is read, put at the monitor's corner) be a fullscreen app on `monitor`? The rule of [`judge`], on the frame it comes
/// back to, because a minimised window has no frame on the screen.
pub fn restored_is_fullscreen(normal: Rect, monitor: Rect, style: u32, ex_style: u32) -> bool {
    let at_corner = Rect {
        left: monitor.left,
        top: monitor.top,
        right: monitor.left + (normal.right - normal.left),
        bottom: monitor.top + (normal.bottom - normal.top),
    };
    fullscreen::is_fullscreen_window(at_corner, monitor, style, ex_style)
}

/// Is `h`, a window to raise, a fullscreen app (or, when minimised, one that comes back as one)? A raise never joins the
/// thread of such a window (docs/window-switching.md 3.3). The monitor is the one the system puts the window on.
pub fn is_fullscreen_target(h: isize) -> bool {
    let hwnd = HWND(h as *mut _);
    // SAFETY: a plain call on a handle that may be stale (false then).
    if !unsafe { IsIconic(hwnd) }.as_bool() {
        return is_fullscreen_app(h);
    }
    let mut placement = WINDOWPLACEMENT {
        length: size_of::<WINDOWPLACEMENT>() as u32,
        ..Default::default()
    };
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: plain calls; `placement` and `info` are live locals with their sizes set.
    let (known, style, ex_style) = unsafe {
        let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        (
            GetWindowPlacement(hwnd, &mut placement).is_ok()
                && !monitor.is_invalid()
                && GetMonitorInfoW(monitor, &mut info).as_bool(),
            GetWindowLongPtrW(hwnd, GWL_STYLE) as u32,
            GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32,
        )
    };
    let (n, m) = (placement.rcNormalPosition, info.rcMonitor);
    known
        && restored_is_fullscreen(
            Rect {
                left: n.left,
                top: n.top,
                right: n.right,
                bottom: n.bottom,
            },
            Rect {
                left: m.left,
                top: m.top,
                right: m.right,
                bottom: m.bottom,
            },
            style,
            ex_style,
        )
}

/// The foreground window now (one handful of calls for all monitors).
fn read_focus() -> Focus {
    // SAFETY: no preconditions.
    let fg = unsafe { GetForegroundWindow() };
    if fg.0.is_null() {
        return Focus::Keep;
    }
    let mut pid = 0u32;
    // SAFETY: plain query on a handle that may have gone away.
    unsafe { GetWindowThreadProcessId(fg, Some(&mut pid)) };
    // SAFETY: no preconditions.
    let class = windows_set::class_name(fg.0 as isize);
    if pid == unsafe { GetCurrentProcessId() } || fullscreen::is_task_switcher_class(&class) {
        return Focus::Keep;
    }
    if is_surface_class(&class) {
        // SAFETY: plain window queries on a handle that may have gone away (they then fail).
        let on_screen = dbb_win::window::is_visible(fg)
            && !unsafe { IsIconic(fg) }.as_bool()
            && !dbb_win::window::is_cloaked(fg);
        // The monitor the system puts the window on, not its frame centre: Start's host is a big window that is not
        // always centred on the monitor it opened on.
        // SAFETY: no preconditions.
        let monitor = unsafe { MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST) };
        return surface_focus(on_screen, monitor.0 as isize);
    }
    match candidate_of(fg.0 as isize) {
        Some(c) => Focus::App(c),
        // A shell surface, or a window that is minimised, hidden or cloaked; or one that is gone (no frame): either way no
        // app window covers anything through the focus.
        None => Focus::Clear,
    }
}

/// The front window of a monitor: the first of `windows` (the apps model's windows of the monitor, the most recently
/// active first, `Model::windows_on`) that is on the screen. A window hidden or cloaked since is passed over for the one
/// active before it.
fn front_of(windows: &[isize]) -> Option<Candidate> {
    windows.iter().find_map(|&h| candidate_of(h))
}

/// What one foreground event reads: the focus and the front window of each monitor, once. The fullscreen rule
/// ([`Reading::judge`]) and the auto-hiding docks ([`Reading::behind`], `dock::dodge`) both use it, so the windows of a
/// monitor are not read twice.
#[derive(Clone, Debug)]
pub struct Reading {
    focus: Focus,
    /// The monitor Start is on while it is the foreground window (`top_bar::start_monitor`).
    start: Option<isize>,
    /// The front window of each monitor, in the order of the monitors read.
    fronts: Vec<Option<Candidate>>,
}

impl Reading {
    /// Reads the foreground window and the front window of each of `monitors` now. `model`: the apps model, which knows
    /// the front window of a monitor the focus is not on; without it only the foreground window can tell.
    pub fn read(monitors: &[MonitorDesc], model: Option<&Model>) -> Self {
        let fronts = monitors
            .iter()
            .map(|m| model.and_then(|model| front_of(&model.windows_on(&m.device))))
            .collect();
        Reading {
            focus: read_focus(),
            start: crate::top_bar::start_monitor(),
            fronts,
        }
    }

    /// The monitor Start is on while it is the foreground window.
    pub fn start(&self) -> Option<isize> {
        self.start
    }

    /// For each of `monitors` (the ones read), whether a fullscreen app runs on it.
    pub fn judge(&self, monitors: &[MonitorDesc]) -> Vec<bool> {
        self.judge_by(monitors)
            .iter()
            .map(Option::is_some)
            .collect()
    }

    /// [`Reading::judge`] with the window that made each monitor fullscreen.
    pub fn judge_by(&self, monitors: &[MonitorDesc]) -> Vec<Option<(Candidate, Source)>> {
        monitors
            .iter()
            .zip(&self.fronts)
            .map(|(m, front)| judge_by(self.focus, || *front, m.rect, m.handle))
            .collect()
    }

    /// The front window of each monitor that has one, for `dock::dodge`.
    pub fn behind(&self, monitors: &[MonitorDesc]) -> Vec<dodge::Behind> {
        monitors
            .iter()
            .zip(&self.fronts)
            .filter_map(|(m, front)| {
                front.map(|c| dodge::Behind {
                    monitor: m.rect,
                    frame: c.frame,
                })
            })
            .collect()
    }
}

/// For each of `monitors`, whether a fullscreen app runs on it now (one [`Reading`]).
pub fn evaluate(monitors: &[MonitorDesc], model: Option<&Model>) -> Vec<bool> {
    Reading::read(monitors, model).judge(monitors)
}

/// One `FullscreenWatcher` (a WinEvent hook thread, asleep while idle) for all monitors: it hears the foreground
/// window only (`dbb_win::backdrop::win_events::Scope::Foreground`). Each change only posts `WM_APP_FULLSCREEN`;
/// the UI thread re-evaluates every monitor. The same hooks post `WM_APP_FOREGROUND` for the auto-hiding dock
/// (`dock::dodge`): no hook of its own.
#[derive(Default)]
pub struct Watchers {
    watcher: Option<FullscreenWatcher>,
}

impl Watchers {
    /// Replaces the watcher: it covers every monitor, ignoring `ours` (the bar windows).
    pub fn restart(&mut self, monitors: &[MonitorDesc], ours: &[isize]) {
        self.watcher = None;
        if monitors.is_empty() {
            return;
        }
        let infos = monitors.iter().map(MonitorDesc::info).collect();
        match FullscreenWatcher::start_many(
            infos,
            ours.to_vec(),
            |_| msgs::post_fullscreen(),
            msgs::post_foreground,
        ) {
            Ok(w) => self.watcher = Some(w),
            Err(e) => log::warn!("fullscreen watcher: {e} (only ABN_FULLSCREENAPP will tell)"),
        }
    }

    pub fn stop(&mut self) {
        self.watcher = None;
    }
}

#[cfg(test)]
mod tests;

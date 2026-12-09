//! The per-monitor fullscreen rule of docs/shell-design.md 4.4. The window test (covers the monitor, no caption, not
//! click-through, not a shell surface) is `dbb_win::backdrop::fullscreen`; the choice of the window is [`judge`]: **the
//! front window of each monitor** (the foreground window when it is on the monitor, else the window last active there, as
//! the auto-hiding dock reads it), so a game on one monitor stays fullscreen while the focus is on another. This module is
//! also the hysteresis around it ([`FullscreenState`], pure) and the watchers that wake the UI thread ([`Watchers`]).
//!
//! While a monitor runs a fullscreen app its bars drop out of topmost; leaving waits [`RESTORE_DELAY_MS`] before they
//! come back (LB4's note: a game that re-creates its window would flicker the bars otherwise). Start opening on the
//! monitor is the exception ([`FullscreenState::observe_start`]): its bars are topmost at once. So is the launcher's
//! panel ([`summon`], [`FullscreenState::observe_panel`]); the bars of a summon come and go with a slide and a fade
//! ([`presence`]).

use std::time::{Duration, Instant};

use dbb_win::backdrop::{fullscreen, windows_set, FullscreenWatcher};
use windows::Win32::{
    Foundation::HWND,
    Graphics::Gdi::{MonitorFromWindow, MONITOR_DEFAULTTONEAREST},
    System::Threading::GetCurrentProcessId,
    UI::WindowsAndMessaging::{
        GetForegroundWindow, GetWindowLongPtrW, GetWindowThreadProcessId, IsIconic, GWL_EXSTYLE,
        GWL_STYLE,
    },
};

use crate::apps::Model;
use crate::bar::Rect;
use crate::dock::dodge;
use crate::monitors::MonitorDesc;
use crate::msgs;

mod judge;
pub mod mouse;
pub mod presence;
mod step;
mod summon;

#[cfg(test)]
pub use judge::judge;
pub use judge::{describe_verdict, judge_by, Source};
pub use presence::{Move, Presence};
pub use step::{judge_monitor, Judged};
pub use summon::{Facts, Reach};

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
    /// The launcher's summon of this monitor's bars ([`summon`]).
    summon: summon::Summon,
    /// The window last judged fullscreen on this monitor (`Candidate::hwnd`): as the front window it may be a pixel short
    /// of covering the monitor ([`judge::SLACK_PX`]). Forgotten when it is no longer the front window.
    game: Option<isize>,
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
    /// The window (`HWND` as an integer).
    pub hwnd: isize,
    /// Its extended frame bounds.
    pub frame: Rect,
    pub style: u32,
    pub ex_style: u32,
}

/// The foreground window as far as the rule is concerned.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Focus {
    /// A real, visible window of ours has the focus (a bar, a menu, a popover, the launcher's panel): it says nothing about
    /// any monitor, every monitor keeps its own front window, and a game in front of a monitor is not the foreground.
    Ours,
    /// A transient reading that says nothing: no foreground window for a moment, the Alt+Tab or Task View host,
    /// `ForegroundStaging`, a window of ours that is hidden but still the foreground one, or a window that is gone. Every
    /// monitor keeps its own front window, and the summon and the mouse hook stay as they were (`Reach::Unsure`).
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
        hwnd: h,
        frame,
        style,
        ex_style,
    })
}

/// The window class that Windows leaves as the foreground window while it hands the focus over.
const STAGING_CLASS: &str = "ForegroundStaging";

/// Is `class` a window that is the foreground one only while the focus is handed over (the Alt+Tab or Task View host,
/// `ForegroundStaging`)? Such a reading is [`Focus::Keep`].
fn is_transient_class(class: &str) -> bool {
    fullscreen::is_task_switcher_class(class) || class == STAGING_CLASS
}

/// What a foreground window of ours says: [`Focus::Ours`] while it is on the screen, a transient [`Focus::Keep`] when it is
/// hidden, minimised or cloaked but still the foreground window.
fn own_focus(on_screen: bool) -> Focus {
    if on_screen {
        Focus::Ours
    } else {
        Focus::Keep
    }
}

/// What the foreground window `fg` says when it is ours (`ours`) or a transient host ([`Focus::Keep`]); `None`: it is an
/// ordinary window of someone else.
fn own_or_transient(fg: HWND, ours: bool, class: &str) -> Option<Focus> {
    if is_transient_class(class) {
        return Some(Focus::Keep);
    }
    if !ours {
        return None;
    }
    // SAFETY: plain window queries on a handle that may have gone away (they then fail).
    let on_screen = dbb_win::window::is_visible(fg)
        && !unsafe { IsIconic(fg) }.as_bool()
        && !dbb_win::window::is_cloaked(fg);
    Some(own_focus(on_screen))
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
    // SAFETY: no preconditions.
    let ours = pid == unsafe { GetCurrentProcessId() };
    if let Some(focus) = own_or_transient(fg, ours, &class) {
        return focus;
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

    /// The foreground window as it was read.
    pub fn focus(&self) -> Focus {
        self.focus
    }

    /// The front window of the monitor `index` (of the list read).
    pub fn front(&self, index: usize) -> Option<Candidate> {
        self.fronts.get(index).copied().flatten()
    }

    /// What was read for the monitor `index` (of the list read), for the log: the focus and the front window.
    pub fn describe(&self, index: usize) -> String {
        let window = |c: &Candidate| {
            format!(
                "{:#x}: {},{},{},{} style {:#x} ex {:#x}",
                c.hwnd,
                c.frame.left,
                c.frame.top,
                c.frame.right,
                c.frame.bottom,
                c.style,
                c.ex_style
            )
        };
        let focus = match self.focus {
            Focus::Ours => "focus ours".to_string(),
            Focus::Keep => "focus transient".to_string(),
            Focus::Clear => "focus none".to_string(),
            Focus::Shell(h) => format!("focus shell surface on {h:#x}"),
            Focus::App(c) => format!("focus app ({})", window(&c)),
        };
        let front = match self.front(index) {
            Some(c) => format!("front ({})", window(&c)),
            None => "front none".to_string(),
        };
        format!("{focus}, {front}")
    }

    /// The verdict for the monitor `index` (`m`): which window makes it fullscreen. `known`: the window last judged
    /// fullscreen there ([`judge_by`]).
    pub fn judge_one(
        &self,
        index: usize,
        m: &MonitorDesc,
        known: Option<isize>,
    ) -> Option<(Candidate, Source)> {
        let front = self.fronts.get(index).copied().flatten();
        judge_by(self.focus, || front, m.rect, m.handle, known)
    }

    /// For each of `monitors` (the ones read), whether a fullscreen app runs on it. `known`: the window last judged
    /// fullscreen on each, in the same order (missing ones: none).
    pub fn judge(&self, monitors: &[MonitorDesc], known: &[Option<isize>]) -> Vec<bool> {
        monitors
            .iter()
            .enumerate()
            .map(|(i, m)| {
                self.judge_one(i, m, known.get(i).copied().flatten())
                    .is_some()
            })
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

/// For each of `monitors`, whether a fullscreen app runs on it now (one [`Reading`]); `known`: [`Reading::judge`].
pub fn evaluate(
    monitors: &[MonitorDesc],
    model: Option<&Model>,
    known: &[Option<isize>],
) -> Vec<bool> {
    Reading::read(monitors, model).judge(monitors, known)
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
mod panel_tests;
#[cfg(test)]
mod tests;

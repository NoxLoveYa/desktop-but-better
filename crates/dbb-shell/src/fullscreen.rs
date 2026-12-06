//! The per-monitor fullscreen rule of docs/shell-design.md 4.4. The window test (covers the monitor, no caption, not
//! click-through, not a shell surface) is `dbb_win::backdrop::fullscreen`; the choice of the window is [`judge`]: **the
//! front window of each monitor** (the foreground window when it is on the monitor, else the window last active there, as
//! the auto-hiding dock reads it), so a game on one monitor stays fullscreen while the focus is on another. This module is
//! also the hysteresis around it ([`FullscreenState`], pure) and the watchers that wake the UI thread ([`Watchers`]).
//!
//! While a monitor runs a fullscreen app its bars drop out of topmost; leaving waits [`RESTORE_DELAY_MS`] before they
//! come back (LB4's note: a game that re-creates its window would flicker the bars otherwise).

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
}

impl FullscreenState {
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
pub fn judge(
    focus: Focus,
    front: impl FnOnce() -> Option<Candidate>,
    monitor: Rect,
    handle: isize,
) -> bool {
    let covers =
        |c: &Candidate| fullscreen::is_fullscreen_window(c.frame, monitor, c.style, c.ex_style);
    match focus {
        Focus::App(c) if covers(&c) => true,
        Focus::App(c) if is_on(c.frame, monitor) => false,
        Focus::Shell(h) if h == handle => false,
        _ => front().is_some_and(|c| covers(&c)),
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
    if SURFACE_CLASSES.contains(&class.as_str()) {
        // SAFETY: plain window queries on a handle that may have gone away (they then fail).
        let on_screen = dbb_win::window::is_visible(fg)
            && !unsafe { IsIconic(fg) }.as_bool()
            && !dbb_win::window::is_cloaked(fg);
        if on_screen {
            // The monitor the system puts the window on, not its frame centre: Start's host is a big window that is not
            // always centred on the monitor it opened on.
            // SAFETY: no preconditions.
            let monitor = unsafe { MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST) };
            return Focus::Shell(monitor.0 as isize);
        }
        return Focus::Clear;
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
            fronts,
        }
    }

    /// For each of `monitors` (the ones read), whether a fullscreen app runs on it.
    pub fn judge(&self, monitors: &[MonitorDesc]) -> Vec<bool> {
        monitors
            .iter()
            .zip(&self.fronts)
            .map(|(m, front)| judge(self.focus, || *front, m.rect, m.handle))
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
mod tests {
    use super::*;

    #[test]
    fn a_fullscreen_app_hides_the_bars_once() {
        let mut s = FullscreenState::default();
        assert_eq!(s.observe(false), Step::None);
        assert_eq!(s.observe(true), Step::Hide);
        assert!(s.hidden());
        assert_eq!(
            s.observe(true),
            Step::None,
            "further events while it runs do nothing"
        );
    }

    #[test]
    fn leaving_waits_for_the_timer_and_the_timer_restores() {
        let mut s = FullscreenState::default();
        s.observe(true);
        assert_eq!(s.observe(false), Step::StartRestore);
        assert!(s.hidden() && s.restoring());
        assert_eq!(s.observe(false), Step::None, "the timer is armed once");
        assert_eq!(s.restore_due(false), Step::Restore);
        assert!(!s.hidden() && !s.restoring());
    }

    #[test]
    fn an_app_that_comes_back_inside_the_delay_keeps_the_bars_down() {
        let mut s = FullscreenState::default();
        s.observe(true);
        s.observe(false);
        assert_eq!(s.observe(true), Step::CancelRestore);
        assert!(s.hidden() && !s.restoring());
        // A late timer from the earlier arm finds nothing to do.
        assert_eq!(s.restore_due(false), Step::None);
        assert!(s.hidden());
    }

    #[test]
    fn a_timer_that_finds_the_app_again_does_not_restore() {
        let mut s = FullscreenState::default();
        s.observe(true);
        s.observe(false);
        assert_eq!(s.restore_due(true), Step::None);
        assert!(s.hidden() && !s.restoring());
        assert_eq!(
            s.observe(false),
            Step::StartRestore,
            "the next leave starts the delay again"
        );
    }

    #[test]
    fn a_timer_without_a_pending_restore_is_ignored() {
        let mut s = FullscreenState::default();
        assert_eq!(s.restore_due(false), Step::None);
    }

    // --- the front window of each monitor ---------------------------------------------------------------------------

    use windows::Win32::UI::WindowsAndMessaging::{WS_OVERLAPPEDWINDOW, WS_POPUP};

    const fn r(left: i32, top: i32, right: i32, bottom: i32) -> Rect {
        Rect {
            left,
            top,
            right,
            bottom,
        }
    }
    /// Monitor A at the origin, monitor B right of it.
    const A: Rect = r(0, 0, 2560, 1440);
    const B: Rect = r(2560, 0, 5120, 1440);

    fn game(monitor: Rect) -> Candidate {
        Candidate {
            frame: monitor,
            style: WS_POPUP.0,
            ex_style: 0,
        }
    }
    fn browser(frame: Rect) -> Candidate {
        Candidate {
            frame,
            style: WS_OVERLAPPEDWINDOW.0,
            ex_style: 0,
        }
    }
    /// The `HMONITOR`s of the test monitors.
    const A_HANDLE: isize = 1;
    const B_HANDLE: isize = 2;
    fn handle_of(monitor: Rect) -> isize {
        if monitor == A {
            A_HANDLE
        } else {
            B_HANDLE
        }
    }
    /// What the rule says for `monitor` with the focus `focus` and the front window `front` of that monitor.
    fn says(focus: Focus, front: Option<Candidate>, monitor: Rect) -> bool {
        judge(focus, || front, monitor, handle_of(monitor))
    }

    #[test]
    fn a_game_on_one_monitor_stays_fullscreen_while_the_focus_is_on_the_other() {
        let on_a = Focus::App(browser(r(200, 100, 1800, 1000)));
        assert!(
            says(on_a, Some(game(B)), B),
            "a click on a window of monitor A: B's game still covers B"
        );
        assert!(!says(on_a, Some(game(B)), A), "and A has no fullscreen app");
        // The focus is on the game itself: it decides without the model.
        assert!(says(Focus::App(game(B)), None, B));
        assert!(
            !says(Focus::App(game(B)), None, A),
            "a game on B is not one on A"
        );
    }

    #[test]
    fn a_menu_a_popover_the_desktop_or_the_start_menu_do_not_take_a_monitor_from_its_game() {
        for focus in [Focus::Keep, Focus::Clear] {
            assert!(says(focus, Some(game(B)), B), "{focus:?}");
        }
        // No front window on the monitor (the game closed or was minimised): the monitor is free again.
        for focus in [
            Focus::Keep,
            Focus::Clear,
            Focus::App(browser(r(200, 100, 1800, 1000))),
        ] {
            assert!(!says(focus, None, B), "{focus:?}");
        }
    }

    #[test]
    fn a_normal_window_in_front_of_the_game_on_its_own_monitor_does_bring_the_bars_back() {
        // Alt+Tab to a browser on B: it has the focus and is not fullscreen, whatever the game behind it is.
        let browser_on_b = Focus::App(browser(r(2800, 100, 4400, 1000)));
        assert!(!says(browser_on_b, Some(game(B)), B));
        // A framed maximised window on B is not fullscreen either.
        assert!(!says(
            Focus::Keep,
            Some(browser(r(2552, -8, 5128, 1448))),
            B
        ));
    }

    #[test]
    fn a_frame_that_is_a_pixel_too_big_is_on_one_monitor_only() {
        // A game on A whose frame reaches 1 px into B (the frame bounds of a borderless window): it is not a window of B,
        // so it does not decide for B's own game.
        let on_a = Focus::App(Candidate {
            frame: r(-1, -1, 2561, 1441),
            style: WS_POPUP.0,
            ex_style: 0,
        });
        assert!(says(on_a, Some(game(B)), B));
        assert!(says(on_a, None, A));
        assert!(!says(on_a, None, B));
    }

    #[test]
    fn the_front_is_not_read_when_the_focus_decides() {
        let on_b = Focus::App(browser(r(2800, 100, 4400, 1000)));
        assert!(!judge(on_b, || panic!("the focus decides"), B, B_HANDLE));
        assert!(judge(
            Focus::App(game(B)),
            || panic!("the focus decides"),
            B,
            B_HANDLE
        ));
        assert!(!judge(
            Focus::Shell(B_HANDLE),
            || panic!("the focus decides"),
            B,
            B_HANDLE
        ));
    }

    #[test]
    fn start_on_the_game_monitor_brings_its_bars_back_and_leaves_the_other_games_alone() {
        // Games on both monitors; Start opens on B.
        let start_on_b = Focus::Shell(B_HANDLE);
        assert!(
            !says(start_on_b, Some(game(B)), B),
            "B: Start is the front, not a game"
        );
        assert!(
            says(start_on_b, Some(game(A)), A),
            "A: its game still covers it"
        );
        // Start on A in the same situation.
        let start_on_a = Focus::Shell(A_HANDLE);
        assert!(!says(start_on_a, Some(game(A)), A));
        assert!(says(start_on_a, Some(game(B)), B));
    }

    #[test]
    fn start_on_the_other_monitor_changes_nothing_on_the_game_monitor() {
        // The game is on B, A has a browser; Start opens on A.
        let start_on_a = Focus::Shell(A_HANDLE);
        assert!(says(start_on_a, Some(game(B)), B));
        assert!(!says(start_on_a, Some(browser(r(200, 100, 1800, 1000))), A));
        // No game on B: Start on A does not invent one.
        assert!(!says(start_on_a, None, B));
    }

    #[test]
    fn a_frame_over_two_monitors_is_fullscreen_on_both() {
        let both = Focus::App(Candidate {
            frame: r(0, 0, 5120, 1440),
            style: WS_POPUP.0,
            ex_style: 0,
        });
        assert!(says(both, None, A));
        assert!(says(both, None, B));
        // With a caption it is neither, and is on one of them by its centre only (5120 / 2 = 2560 is B's).
        let framed = Focus::App(browser(r(0, 0, 5120, 1440)));
        assert!(
            !says(framed, Some(game(A)), B),
            "centre on B: it decides for B"
        );
        assert!(
            says(framed, Some(game(A)), A),
            "centre not on A: A's own front decides"
        );
    }

    #[test]
    fn a_layout_or_settings_pass_keeps_the_bars_of_a_fullscreen_monitor_down() {
        // Both passes (`layout_all`, `apply_settings`) judge every monitor again and then set the z-order from the states.
        // The game is on B; the owner works on A, clicks a bar, opens a menu: the answer for B never flips.
        let mut b = FullscreenState::default();
        assert_eq!(b.observe(says(Focus::App(game(B)), None, B)), Step::Hide);
        for focus in [
            Focus::App(browser(r(200, 100, 1800, 1000))),
            Focus::Keep,
            Focus::Clear,
            Focus::App(browser(r(10, 10, 900, 700))),
        ] {
            assert_eq!(
                b.observe(says(focus, Some(game(B)), B)),
                Step::None,
                "{focus:?}"
            );
            assert!(
                b.hidden() && !b.restoring(),
                "{focus:?}: the bars of B stay out of topmost"
            );
        }
        // The game quits: the usual delay, then topmost again.
        assert_eq!(b.observe(says(Focus::Clear, None, B)), Step::StartRestore);
        assert_eq!(b.restore_due(says(Focus::Clear, None, B)), Step::Restore);
    }
}

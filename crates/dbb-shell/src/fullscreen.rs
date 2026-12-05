//! The per-monitor fullscreen rule of docs/shell-design.md 4.4. The rule itself (foreground window, covers the
//! monitor, no caption, not click-through) is `dbb_win::backdrop::fullscreen`; this module is the hysteresis around
//! it ([`FullscreenState`], pure) and the watchers that wake the UI thread ([`Watchers`]).
//!
//! While a monitor runs a fullscreen app its bars drop out of topmost; leaving waits [`RESTORE_DELAY_MS`] before they
//! come back (LB4's note: a game that re-creates its window would flicker the bars otherwise).

use dbb_win::backdrop::{fullscreen, FullscreenWatcher};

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

/// Is a fullscreen app on `monitor` now? `ignore` are our own windows.
pub fn is_fullscreen_now(monitor: &MonitorDesc, ignore: &[isize]) -> bool {
    fullscreen::current(&monitor.info(), ignore).is_some()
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
        match FullscreenWatcher::start_many(infos, ours.to_vec(), |_| msgs::post_fullscreen(), msgs::post_foreground) {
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
        assert_eq!(s.observe(true), Step::None, "further events while it runs do nothing");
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
        assert_eq!(s.observe(false), Step::StartRestore, "the next leave starts the delay again");
    }

    #[test]
    fn a_timer_without_a_pending_restore_is_ignored() {
        let mut s = FullscreenState::default();
        assert_eq!(s.restore_due(false), Step::None);
    }
}

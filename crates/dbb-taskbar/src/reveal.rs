//! PURE: "Show the Windows taskbar" (docs/shell-design.md 3.6, T4). The guard pauses hiding on request, shows the
//! taskbar windows and resumes when the foreground has been on the taskbar (or one of its flyouts) and then leaves it.
//! No OS calls; compiles and tests on any OS with a fake clock.
//!
//! Nothing here touches the state file or the auto-hide setting: a reveal is only "the hide sweeps are paused", so
//! every restore path (quit, crash, watchdog, logoff) works as if no reveal had happened.

/// The foreground never reached the taskbar (the focus request failed, or the user did nothing): the reveal ends
/// after this long. Once the foreground has been on the taskbar there is no timeout; leaving it ends the reveal.
pub const REVEAL_TIMEOUT_MS: u64 = 10_000;

/// Explorer-owned top-level classes that belong to the taskbar: the taskbars, the tray overflow flyouts, the thumbnail
/// previews, the quick settings and notification flyouts.
const TASKBAR_CLASSES: [&str; 8] = [
    "Shell_TrayWnd",
    "Shell_SecondaryTrayWnd",
    "NotifyIconOverflowWindow",
    "TopLevelWindowForOverflowXamlIsland",
    "XamlExplorerHostIslandWindow",
    "ControlCenterWindow",
    "TaskListThumbnailWnd",
    "TaskListOverlayWnd",
];

/// `Windows.UI.Core.CoreWindow` is the class of every UWP surface; only the ones of these shell hosts (Start, search,
/// notification centre, calendar and quick settings flyouts) count as taskbar.
const CORE_WINDOW_CLASS: &str = "Windows.UI.Core.CoreWindow";
const SHELL_HOSTS: [&str; 5] =
    ["StartMenuExperienceHost.exe", "SearchHost.exe", "SearchApp.exe", "ShellExperienceHost.exe", "ShellHost.exe"];

/// Does [`is_taskbar_surface`] need the image file name of the window's process for this class?
pub fn needs_exe(class: &str) -> bool {
    class == CORE_WINDOW_CLASS
}

/// Is the foreground window with this class (and, for a `CoreWindow`, this image file name) part of the taskbar's
/// surface? `exe` may be empty when it is unknown: a `CoreWindow` then does not count.
pub fn is_taskbar_surface(class: &str, exe: &str) -> bool {
    if class == CORE_WINDOW_CLASS {
        return SHELL_HOSTS.iter().any(|h| h.eq_ignore_ascii_case(exe));
    }
    TASKBAR_CLASSES.contains(&class)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Active {
    /// The foreground has been on the taskbar since the reveal began.
    seen: bool,
    /// End of the reveal if `seen` stays false.
    deadline: u64,
    /// The first taskbar show event after the start still has to move the focus to the taskbar.
    focus_pending: bool,
}

/// What the foreground change does to a reveal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Foreground {
    /// Nothing changes (no reveal, or the taskbar has not had the focus yet, or it still has it).
    Keep,
    /// The foreground left the taskbar: the reveal is over, hide again.
    Leave,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Reveal {
    active: Option<Active>,
}

impl Reveal {
    pub fn is_active(&self) -> bool {
        self.active.is_some()
    }

    /// Begin (or restart) a reveal. `fg_on_taskbar`: the foreground is on the taskbar already. A restart while one runs
    /// only renews the timeout and asks for the focus again.
    pub fn start(&mut self, now: u64, fg_on_taskbar: bool) {
        self.active = Some(Active { seen: fg_on_taskbar, deadline: now.saturating_add(REVEAL_TIMEOUT_MS), focus_pending: true });
    }

    /// End it. `true` when one was running.
    pub fn stop(&mut self) -> bool {
        self.active.take().is_some()
    }

    /// The foreground moved to a window; `on_taskbar` says whether that window is part of the taskbar's surface.
    /// Only a foreground that was on the taskbar first can leave it: the window the user came from may still be
    /// getting the focus back (a closing menu) right after the request.
    pub fn foreground(&mut self, on_taskbar: bool) -> Foreground {
        let Some(a) = self.active.as_mut() else { return Foreground::Keep };
        if on_taskbar {
            a.seen = true;
            a.focus_pending = false;
            return Foreground::Keep;
        }
        if a.seen {
            self.active = None;
            Foreground::Leave
        } else {
            Foreground::Keep
        }
    }

    /// The safety timeout: `true` (and the reveal is over) when the foreground never reached the taskbar in time.
    pub fn expire(&mut self, now: u64) -> bool {
        match self.active {
            Some(Active { seen: false, deadline, .. }) if deadline <= now => {
                self.active = None;
                true
            }
            _ => false,
        }
    }

    /// When the OS timer must fire; `None` once the foreground has been on the taskbar (no timeout) or without a reveal.
    pub fn deadline(&self) -> Option<u64> {
        self.active.filter(|a| !a.seen).map(|a| a.deadline)
    }

    /// `true` once: the taskbar windows are shown now, so the focus request can go out. Called on a show event.
    pub fn take_focus_request(&mut self) -> bool {
        match self.active.as_mut() {
            Some(a) if a.focus_pending && !a.seen => {
                a.focus_pending = false;
                true
            }
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_taskbar_classes_and_the_shell_hosts_count_other_windows_do_not() {
        for c in ["Shell_TrayWnd", "Shell_SecondaryTrayWnd", "NotifyIconOverflowWindow", "TopLevelWindowForOverflowXamlIsland"] {
            assert!(is_taskbar_surface(c, ""), "{c}");
        }
        for exe in ["StartMenuExperienceHost.exe", "SearchHost.exe", "ShellExperienceHost.exe", "searchhost.EXE"] {
            assert!(is_taskbar_surface("Windows.UI.Core.CoreWindow", exe), "{exe}");
        }
        // A CoreWindow of an ordinary UWP app, or of unknown origin, is an app.
        assert!(!is_taskbar_surface("Windows.UI.Core.CoreWindow", "Calculator.exe"));
        assert!(!is_taskbar_surface("Windows.UI.Core.CoreWindow", ""));
        // An explorer.exe file window is not the taskbar, and a shell host's other classes are not flyouts.
        assert!(!is_taskbar_surface("CabinetWClass", ""));
        assert!(!is_taskbar_surface("Notepad", "SearchHost.exe"));
        assert!(!is_taskbar_surface("", ""));
    }

    #[test]
    fn a_reveal_ends_when_the_foreground_leaves_the_taskbar() {
        let mut r = Reveal::default();
        assert!(!r.is_active());
        r.start(1_000, false);
        assert_eq!(r.deadline(), Some(1_000 + REVEAL_TIMEOUT_MS));
        assert_eq!(r.foreground(true), Foreground::Keep); // the taskbar got the focus
        assert_eq!(r.deadline(), None, "no timeout once the taskbar had the focus");
        assert_eq!(r.foreground(true), Foreground::Keep); // a flyout of the taskbar: still the taskbar
        assert_eq!(r.foreground(false), Foreground::Leave);
        assert!(!r.is_active());
        assert_eq!(r.foreground(false), Foreground::Keep, "no reveal: nothing to leave");
    }

    #[test]
    fn the_window_the_user_came_from_does_not_end_it_before_the_taskbar_had_the_focus() {
        let mut r = Reveal::default();
        r.start(0, false);
        assert_eq!(r.foreground(false), Foreground::Keep); // the closing menu gives the focus back
        assert!(r.is_active());
        assert_eq!(r.foreground(true), Foreground::Keep);
        assert_eq!(r.foreground(false), Foreground::Leave);
    }

    #[test]
    fn a_foreground_that_is_on_the_taskbar_at_the_start_can_leave_at_once() {
        let mut r = Reveal::default();
        r.start(0, true);
        assert_eq!(r.deadline(), None);
        assert_eq!(r.foreground(false), Foreground::Leave);
    }

    #[test]
    fn the_timeout_ends_a_reveal_the_taskbar_never_got_the_focus_in() {
        let mut r = Reveal::default();
        r.start(5_000, false);
        assert!(!r.expire(5_000 + REVEAL_TIMEOUT_MS - 1));
        assert!(r.is_active());
        assert!(r.expire(5_000 + REVEAL_TIMEOUT_MS));
        assert!(!r.is_active());
        assert!(!r.expire(u64::MAX), "nothing left to expire");
        assert_eq!(r.deadline(), None);
    }

    #[test]
    fn the_timeout_does_not_end_a_reveal_while_the_taskbar_has_the_focus() {
        let mut r = Reveal::default();
        r.start(0, false);
        r.foreground(true);
        assert!(!r.expire(u64::MAX));
        assert!(r.is_active());
    }

    #[test]
    fn stop_ends_it_and_reports_whether_one_ran() {
        let mut r = Reveal::default();
        assert!(!r.stop());
        r.start(0, false);
        assert!(r.stop());
        assert!(!r.is_active());
        assert!(!r.stop());
    }

    #[test]
    fn a_second_start_renews_the_timeout_and_the_focus_request() {
        let mut r = Reveal::default();
        r.start(0, false);
        assert!(r.take_focus_request());
        assert!(!r.take_focus_request(), "once per start");
        r.start(4_000, false);
        assert_eq!(r.deadline(), Some(4_000 + REVEAL_TIMEOUT_MS));
        assert!(r.take_focus_request());
    }

    #[test]
    fn no_focus_request_once_the_taskbar_has_the_focus_or_without_a_reveal() {
        let mut r = Reveal::default();
        assert!(!r.take_focus_request());
        r.start(0, true);
        assert!(!r.take_focus_request());
        r.start(0, false);
        r.foreground(true);
        assert!(!r.take_focus_request());
    }
}

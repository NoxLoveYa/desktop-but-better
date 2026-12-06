//! PURE: "Show the Windows taskbar" (docs/shell-design.md 3.6, T4). The guard pauses hiding on request, shows the
//! taskbar windows and resumes when the foreground has been on the taskbar (or one of its flyouts) and then leaves it.
//! No OS calls; compiles and tests on any OS with a fake clock.
//!
//! Nothing here touches the state file or the auto-hide setting: a reveal is only "the hide sweeps are paused", so
//! every restore path (quit, crash, watchdog, logoff) works as if no reveal had happened.

/// The foreground never reached the taskbar (the focus request failed, or the user did nothing): the reveal ends
/// after this long. Once the foreground has been on the taskbar, leaving it ends the reveal; a foreground that is
/// hidden, cloaked or gone ([`Surface::Ignored`]) is looked at again, for this long at most.
pub const REVEAL_TIMEOUT_MS: u64 = 10_000;

/// Delay of the one-shot re-check of an [`Surface::Ignored`] foreground (no polling: one timer, armed only then).
pub const RECHECK_MS: u64 = 1_000;

/// The taskbar windows themselves: a window owned by one of them (a menu, a jump list) is part of the taskbar.
const TASKBAR_CLASSES: [&str; 2] = ["Shell_TrayWnd", "Shell_SecondaryTrayWnd"];

/// Top-level classes of the shell process that are not the taskbar: the file windows and the desktop.
const EXPLORER_APP_CLASSES: [&str; 3] = ["CabinetWClass", "Progman", "WorkerW"];

/// `Windows.UI.Core.CoreWindow` is the class of every UWP surface; only the ones of these shell hosts (Start, search,
/// notification centre, calendar and quick settings flyouts) count as taskbar.
const CORE_WINDOW_CLASS: &str = "Windows.UI.Core.CoreWindow";
const SHELL_HOSTS: [&str; 5] = [
    "StartMenuExperienceHost.exe",
    "SearchHost.exe",
    "SearchApp.exe",
    "ShellExperienceHost.exe",
    "ShellHost.exe",
];

/// Is `class` a taskbar window (`Shell_TrayWnd`, `Shell_SecondaryTrayWnd`)? For the root owner of another window.
pub fn is_taskbar_window_class(class: &str) -> bool {
    TASKBAR_CLASSES.contains(&class)
}

/// Does [`classify`] need the image file name of the window's process for this class?
pub fn needs_exe(class: &str) -> bool {
    class == CORE_WINDOW_CLASS
}

/// What the OS layer read about a foreground window when the guard handles the change (not when it happened: the
/// window may be gone or hidden by then).
#[derive(Debug, Clone, Copy, Default)]
pub struct Window<'a> {
    /// `IsWindow`.
    pub exists: bool,
    /// `IsWindowVisible`.
    pub visible: bool,
    /// `DWMWA_CLOAKED` is not zero.
    pub cloaked: bool,
    pub class: &'a str,
    /// Image file name of the window's process; only read for a `CoreWindow` (see [`needs_exe`]).
    pub exe: &'a str,
    /// The window belongs to the shell process (the one that owns `Shell_TrayWnd`).
    pub in_shell_process: bool,
    /// The root owner (`GA_ROOTOWNER`) of the window is a taskbar window ([`is_taskbar_window_class`]).
    pub owner_is_taskbar: bool,
}

/// How the guard sees a foreground window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Surface {
    /// Part of the taskbar: the taskbars, their menus and jump lists, the tray flyouts, Start, search, the quick
    /// settings and notification flyouts.
    Taskbar,
    /// Any other window: an app (or the user's file window).
    Other,
    /// Not a real change of the user's focus: the window is gone, hidden or cloaked. Apps give a hidden window the
    /// foreground right before they show their tray menu.
    Ignored,
}

/// The ownership rule (docs/shell-design.md 3.6). A window that is gone, not visible or cloaked is [`Surface::Ignored`].
/// Otherwise it is the taskbar's when it is the `CoreWindow` of a shell host, or its root owner is a taskbar window, or
/// it belongs to the shell process and is neither a file window nor the desktop.
pub fn classify(w: &Window) -> Surface {
    if !w.exists || !w.visible || w.cloaked {
        return Surface::Ignored;
    }
    let host =
        w.class == CORE_WINDOW_CLASS && SHELL_HOSTS.iter().any(|h| h.eq_ignore_ascii_case(w.exe));
    if host
        || w.owner_is_taskbar
        || (w.in_shell_process && !EXPLORER_APP_CLASSES.contains(&w.class))
    {
        Surface::Taskbar
    } else {
        Surface::Other
    }
}

/// A foreground change to another window more than this long after the start has no use for the focus request any more:
/// the user (or an app) took the focus elsewhere, so a late request would steal it.
pub const LATE_FOCUS_MS: u64 = 200;

/// A rediscovery or display change (instead of a show event) carries the owed focus request only this long after the
/// start; later ones are not ours and must not steal the focus.
pub const RESYNC_FOCUS_MS: u64 = 1_000;

/// A point on the screen (physical pixels): the monitor whose taskbar gets the focus.
pub type Point = (i32, i32);

/// The taskbar to focus. `taskbars` are `(hwnd, is_primary, monitor)`; `wanted` is the monitor the request came from.
/// The taskbar on that monitor, else the primary one, else `None`.
pub fn pick_target<M: PartialEq + Copy>(
    taskbars: &[(isize, bool, M)],
    wanted: Option<M>,
) -> Option<isize> {
    wanted
        .and_then(|m| taskbars.iter().find(|t| t.2 == m))
        .or_else(|| taskbars.iter().find(|t| t.1))
        .map(|t| t.0)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Active {
    /// The foreground has been on the taskbar since the reveal began.
    seen: bool,
    /// End of the reveal if `seen` stays false.
    deadline: u64,
    /// The first taskbar show event after the start still has to move the focus to the taskbar.
    focus_pending: bool,
    /// When the reveal (re)started.
    started: u64,
    /// The monitor of the request, for the focus.
    point: Option<Point>,
    /// The foreground is an [`Surface::Ignored`] window (after the taskbar had the focus) since this time.
    ignored_since: Option<u64>,
    /// When the foreground is read again (only with `ignored_since`).
    recheck_at: Option<u64>,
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

    /// Begin (or restart) a reveal. `fg_on_taskbar`: the foreground is on the taskbar already. `point`: the monitor
    /// whose taskbar gets the focus (`None`: the primary one). A restart while one runs only renews the timeout and
    /// asks for the focus again.
    pub fn start(&mut self, now: u64, fg_on_taskbar: bool, point: Option<Point>) {
        self.active = Some(Active {
            seen: fg_on_taskbar,
            deadline: now.saturating_add(REVEAL_TIMEOUT_MS),
            focus_pending: true,
            started: now,
            point,
            ignored_since: None,
            recheck_at: None,
        });
    }

    /// The monitor the focus request is for.
    pub fn point(&self) -> Option<Point> {
        self.active.and_then(|a| a.point)
    }

    /// End it. `true` when one was running.
    pub fn stop(&mut self) -> bool {
        self.active.take().is_some()
    }

    /// The foreground moved to a window of this `surface`. Only a foreground that was on the taskbar first can leave
    /// it: the window the user came from may still be getting the focus back (a closing menu) right after the request.
    /// A hidden, cloaked or gone window changes nothing at first (an app that gets ready to show a tray menu), but after
    /// the taskbar had the focus it arms one re-check ([`RECHECK_MS`] later, see [`Reveal::recheck`]): the window may
    /// become visible without a new foreground event. Another window more than [`LATE_FOCUS_MS`] after the start drops
    /// a focus request that is still pending.
    pub fn foreground(&mut self, now: u64, surface: Surface) -> Foreground {
        let Some(a) = self.active.as_mut() else {
            return Foreground::Keep;
        };
        match surface {
            Surface::Ignored => {
                if a.seen && a.ignored_since.is_none() {
                    a.ignored_since = Some(now);
                    a.recheck_at = Some(now.saturating_add(RECHECK_MS));
                }
                Foreground::Keep
            }
            Surface::Taskbar => {
                a.seen = true;
                a.focus_pending = false;
                a.ignored_since = None;
                a.recheck_at = None;
                Foreground::Keep
            }
            Surface::Other if a.seen => {
                self.active = None;
                Foreground::Leave
            }
            Surface::Other => {
                if now.saturating_sub(a.started) > LATE_FOCUS_MS {
                    a.focus_pending = false;
                }
                Foreground::Keep
            }
        }
    }

    /// `true` when the re-check of an ignored foreground is due: the caller reads the foreground and calls
    /// [`Reveal::recheck`].
    pub fn recheck_due(&self, now: u64) -> bool {
        self.active
            .and_then(|a| a.recheck_at)
            .is_some_and(|t| t <= now)
    }

    /// The re-check: `surface` is the foreground now. The taskbar has it again: the reveal goes on. Another window
    /// has it: the reveal is over. Still hidden, cloaked or gone: look again, until [`REVEAL_TIMEOUT_MS`] have passed
    /// since the first ignored foreground, then the reveal is over.
    pub fn recheck(&mut self, now: u64, surface: Surface) -> Foreground {
        let Some(a) = self.active.as_mut() else {
            return Foreground::Keep;
        };
        if a.recheck_at.is_none() {
            return Foreground::Keep;
        }
        let since = a.ignored_since.unwrap_or(now);
        match surface {
            Surface::Taskbar => {
                a.ignored_since = None;
                a.recheck_at = None;
                Foreground::Keep
            }
            Surface::Ignored if now.saturating_sub(since) < REVEAL_TIMEOUT_MS => {
                a.recheck_at = Some(now.saturating_add(RECHECK_MS));
                Foreground::Keep
            }
            Surface::Other | Surface::Ignored => {
                self.active = None;
                Foreground::Leave
            }
        }
    }

    /// The safety timeout: `true` (and the reveal is over) when the foreground never reached the taskbar in time.
    pub fn expire(&mut self, now: u64) -> bool {
        match self.active {
            Some(Active {
                seen: false,
                deadline,
                ..
            }) if deadline <= now => {
                self.active = None;
                true
            }
            _ => false,
        }
    }

    /// When the OS timer must fire: the timeout while the foreground never reached the taskbar, the re-check of an
    /// ignored foreground after that; `None` otherwise and without a reveal.
    pub fn deadline(&self) -> Option<u64> {
        self.active.and_then(|a| {
            if a.seen {
                a.recheck_at
            } else {
                Some(a.deadline)
            }
        })
    }

    /// The reveal began no more than [`RESYNC_FOCUS_MS`] ago: a rediscovery or display change may still carry the
    /// owed focus request (explorer's new taskbar windows after our show).
    pub fn started_within_resync_window(&self, now: u64) -> bool {
        self.active
            .is_some_and(|a| now.saturating_sub(a.started) <= RESYNC_FOCUS_MS)
    }

    /// Forget the focus request that is still owed (it came too late to be ours).
    pub fn drop_focus_request(&mut self) {
        if let Some(a) = self.active.as_mut() {
            a.focus_pending = false;
        }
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

    const CORE: &str = "Windows.UI.Core.CoreWindow";

    /// A visible, uncloaked window of another process, with no taskbar owner.
    fn win<'a>(class: &'a str, exe: &'a str) -> Window<'a> {
        Window {
            exists: true,
            visible: true,
            cloaked: false,
            class,
            exe,
            in_shell_process: false,
            owner_is_taskbar: false,
        }
    }

    fn shell<'a>(class: &'a str) -> Window<'a> {
        Window {
            in_shell_process: true,
            ..win(class, "explorer.exe")
        }
    }

    #[test]
    fn the_shell_hosts_count_other_core_windows_do_not() {
        for exe in [
            "StartMenuExperienceHost.exe",
            "SearchHost.exe",
            "SearchApp.exe",
            "ShellExperienceHost.exe",
            "searchhost.EXE",
        ] {
            assert_eq!(classify(&win(CORE, exe)), Surface::Taskbar, "{exe}");
        }
        // A CoreWindow of an ordinary UWP app, or of unknown origin, is an app; so is a shell host's other class.
        assert_eq!(classify(&win(CORE, "Calculator.exe")), Surface::Other);
        assert_eq!(classify(&win(CORE, "")), Surface::Other);
        assert_eq!(classify(&win("Notepad", "SearchHost.exe")), Surface::Other);
        assert_eq!(classify(&win("", "")), Surface::Other);
        assert!(needs_exe(CORE) && !needs_exe("Shell_TrayWnd"));
    }

    #[test]
    fn a_window_of_the_shell_process_is_the_taskbar_except_file_windows_and_the_desktop() {
        // The taskbars, the overflow and thumbnail windows, the XAML menus and jump lists: no class list needed.
        for c in [
            "Shell_TrayWnd",
            "Shell_SecondaryTrayWnd",
            "NotifyIconOverflowWindow",
            "TaskListThumbnailWnd",
            "XamlExplorerHostIslandWindow",
            "#32768",
            "SomeClassOfTheNextWindowsBuild",
        ] {
            assert_eq!(classify(&shell(c)), Surface::Taskbar, "{c}");
        }
        for c in ["CabinetWClass", "Progman", "WorkerW"] {
            assert_eq!(classify(&shell(c)), Surface::Other, "{c}");
        }
        // The same class in another process is no taskbar.
        assert_eq!(classify(&win("Shell_TrayWnd", "evil.exe")), Surface::Other);
    }

    #[test]
    fn a_window_owned_by_a_taskbar_window_is_the_taskbar_whatever_its_process() {
        let w = Window {
            owner_is_taskbar: true,
            ..win("#32768", "other.exe")
        };
        assert_eq!(classify(&w), Surface::Taskbar);
        // Even a file window class: the owner decides.
        let w = Window {
            owner_is_taskbar: true,
            in_shell_process: true,
            ..win("CabinetWClass", "explorer.exe")
        };
        assert_eq!(classify(&w), Surface::Taskbar);
        assert!(
            is_taskbar_window_class("Shell_TrayWnd")
                && is_taskbar_window_class("Shell_SecondaryTrayWnd")
        );
        assert!(!is_taskbar_window_class("CabinetWClass") && !is_taskbar_window_class(""));
    }

    #[test]
    fn a_window_that_is_gone_hidden_or_cloaked_is_ignored() {
        let base = shell("Shell_TrayWnd");
        assert_eq!(
            classify(&Window {
                exists: false,
                ..base
            }),
            Surface::Ignored
        );
        assert_eq!(
            classify(&Window {
                visible: false,
                ..base
            }),
            Surface::Ignored
        );
        assert_eq!(
            classify(&Window {
                cloaked: true,
                ..base
            }),
            Surface::Ignored
        );
        // An app's hidden window before its tray menu, with or without a taskbar owner.
        assert_eq!(
            classify(&Window {
                visible: false,
                ..win("TrayHost", "app.exe")
            }),
            Surface::Ignored
        );
        assert_eq!(
            classify(&Window {
                visible: false,
                owner_is_taskbar: true,
                ..win("X", "")
            }),
            Surface::Ignored
        );
        assert_eq!(classify(&Window::default()), Surface::Ignored);
    }

    #[test]
    fn a_reveal_ends_when_the_foreground_leaves_the_taskbar() {
        let mut r = Reveal::default();
        assert!(!r.is_active());
        r.start(1_000, false, None);
        assert_eq!(r.deadline(), Some(1_000 + REVEAL_TIMEOUT_MS));
        assert_eq!(r.foreground(1_050, Surface::Taskbar), Foreground::Keep); // the taskbar got the focus
        assert_eq!(
            r.deadline(),
            None,
            "no timeout once the taskbar had the focus"
        );
        assert_eq!(r.foreground(1_060, Surface::Taskbar), Foreground::Keep); // a flyout of the taskbar: still the taskbar
        assert_eq!(r.foreground(1_070, Surface::Other), Foreground::Leave);
        assert!(!r.is_active());
        assert_eq!(
            r.foreground(1_080, Surface::Other),
            Foreground::Keep,
            "no reveal: nothing to leave"
        );
    }

    #[test]
    fn an_ignored_foreground_never_ends_a_reveal() {
        // The tray icon's app gives a hidden window the foreground before it shows its menu.
        let mut r = Reveal::default();
        r.start(0, true, None);
        assert_eq!(r.foreground(5_000, Surface::Ignored), Foreground::Keep);
        assert!(r.is_active());
        assert_eq!(r.foreground(5_001, Surface::Taskbar), Foreground::Keep);
        assert_eq!(r.foreground(9_000, Surface::Ignored), Foreground::Keep);
        assert!(r.is_active());
        assert_eq!(r.foreground(9_001, Surface::Other), Foreground::Leave);
    }

    #[test]
    fn an_ignored_foreground_arms_one_recheck_only_after_the_taskbar_had_the_focus() {
        let mut r = Reveal::default();
        r.start(0, false, None);
        r.foreground(10, Surface::Ignored);
        assert_eq!(
            r.deadline(),
            Some(REVEAL_TIMEOUT_MS),
            "before: the timeout covers it"
        );
        assert!(!r.recheck_due(u64::MAX));
        r.foreground(20, Surface::Taskbar);
        assert_eq!(r.deadline(), None);
        r.foreground(3_000, Surface::Ignored);
        assert_eq!(r.deadline(), Some(3_000 + RECHECK_MS));
        r.foreground(3_500, Surface::Ignored); // a second one does not move the bound
        assert_eq!(r.deadline(), Some(3_000 + RECHECK_MS));
        assert!(!r.recheck_due(3_999) && r.recheck_due(4_000));
        r.foreground(3_600, Surface::Taskbar); // back on the taskbar: nothing to re-check
        assert_eq!(r.deadline(), None);
        assert!(!r.recheck_due(u64::MAX));
    }

    #[test]
    fn the_recheck_follows_the_foreground_and_is_bounded() {
        let mut r = Reveal::default();
        r.start(0, true, None);
        r.foreground(100, Surface::Ignored);
        assert_eq!(r.recheck(1_100, Surface::Taskbar), Foreground::Keep);
        assert_eq!(r.deadline(), None);
        // Another window: over.
        r.foreground(2_000, Surface::Ignored);
        assert_eq!(r.recheck(3_000, Surface::Other), Foreground::Leave);
        assert!(!r.is_active());
        // Still ignored: re-armed until REVEAL_TIMEOUT_MS after the first ignored foreground.
        r.start(0, true, None);
        r.foreground(100, Surface::Ignored);
        assert_eq!(r.recheck(1_100, Surface::Ignored), Foreground::Keep);
        assert_eq!(r.deadline(), Some(2_100));
        assert_eq!(
            r.recheck(100 + REVEAL_TIMEOUT_MS - 1, Surface::Ignored),
            Foreground::Keep
        );
        assert_eq!(
            r.recheck(100 + REVEAL_TIMEOUT_MS, Surface::Ignored),
            Foreground::Leave
        );
        assert!(!r.is_active());
        assert_eq!(
            r.recheck(u64::MAX, Surface::Other),
            Foreground::Keep,
            "no reveal"
        );
    }

    #[test]
    fn a_resync_carries_the_owed_focus_request_only_in_the_first_second() {
        let mut r = Reveal::default();
        assert!(!r.started_within_resync_window(0));
        r.start(5_000, false, None);
        assert!(r.started_within_resync_window(5_000 + RESYNC_FOCUS_MS));
        assert!(!r.started_within_resync_window(5_000 + RESYNC_FOCUS_MS + 1));
        r.drop_focus_request();
        assert!(!r.take_focus_request());
    }

    #[test]
    fn the_window_the_user_came_from_does_not_end_it_before_the_taskbar_had_the_focus() {
        let mut r = Reveal::default();
        r.start(0, false, None);
        assert_eq!(r.foreground(10, Surface::Other), Foreground::Keep); // the closing menu gives the focus back
        assert!(r.is_active());
        assert_eq!(r.foreground(20, Surface::Taskbar), Foreground::Keep);
        assert_eq!(r.foreground(30, Surface::Other), Foreground::Leave);
    }

    #[test]
    fn a_foreground_that_is_on_the_taskbar_at_the_start_can_leave_at_once() {
        let mut r = Reveal::default();
        r.start(0, true, None);
        assert_eq!(r.deadline(), None);
        assert_eq!(r.foreground(1, Surface::Other), Foreground::Leave);
    }

    #[test]
    fn a_late_other_foreground_drops_the_pending_focus_request() {
        let mut r = Reveal::default();
        r.start(1_000, false, None);
        // Early (the closing menu): the request stays.
        assert_eq!(
            r.foreground(1_000 + LATE_FOCUS_MS, Surface::Other),
            Foreground::Keep
        );
        assert!(r.take_focus_request());
        // Late: an app took the focus; a show event after that must not steal it back.
        r.start(1_000, false, None);
        assert_eq!(
            r.foreground(1_000 + LATE_FOCUS_MS + 1, Surface::Other),
            Foreground::Keep
        );
        assert!(r.is_active(), "the timeout still ends it");
        assert!(!r.take_focus_request());
        // A late hidden window is not "another window".
        r.start(1_000, false, None);
        r.foreground(5_000, Surface::Ignored);
        assert!(r.take_focus_request());
    }

    #[test]
    fn the_timeout_ends_a_reveal_the_taskbar_never_got_the_focus_in() {
        let mut r = Reveal::default();
        r.start(5_000, false, None);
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
        r.start(0, false, None);
        r.foreground(1, Surface::Taskbar);
        assert!(!r.expire(u64::MAX));
        assert!(r.is_active());
    }

    #[test]
    fn stop_ends_it_and_reports_whether_one_ran() {
        let mut r = Reveal::default();
        assert!(!r.stop());
        r.start(0, false, None);
        assert!(r.stop());
        assert!(!r.is_active());
        assert!(!r.stop());
    }

    #[test]
    fn a_second_start_renews_the_timeout_the_focus_request_and_the_monitor() {
        let mut r = Reveal::default();
        r.start(0, false, Some((10, 20)));
        assert_eq!(r.point(), Some((10, 20)));
        assert!(r.take_focus_request());
        assert!(!r.take_focus_request(), "once per start");
        r.start(4_000, false, None);
        assert_eq!(r.deadline(), Some(4_000 + REVEAL_TIMEOUT_MS));
        assert_eq!(r.point(), None);
        assert!(r.take_focus_request());
    }

    #[test]
    fn no_focus_request_once_the_taskbar_has_the_focus_or_without_a_reveal() {
        let mut r = Reveal::default();
        assert!(!r.take_focus_request());
        assert_eq!(r.point(), None);
        r.start(0, true, None);
        assert!(!r.take_focus_request());
        r.start(0, false, None);
        r.foreground(1, Surface::Taskbar);
        assert!(!r.take_focus_request());
    }

    #[test]
    fn the_focus_goes_to_the_taskbar_on_the_monitor_of_the_request_else_the_primary() {
        // (hwnd, is_primary, monitor)
        let bars = [(0x10, true, 1), (0x20, false, 2), (0x30, false, 3)];
        assert_eq!(pick_target(&bars, Some(2)), Some(0x20));
        assert_eq!(pick_target(&bars, Some(1)), Some(0x10));
        assert_eq!(
            pick_target(&bars, Some(9)),
            Some(0x10),
            "no taskbar there: the primary"
        );
        assert_eq!(pick_target(&bars, None), Some(0x10));
        assert_eq!(
            pick_target(&bars[1..], None),
            None,
            "no primary, no request monitor"
        );
        assert_eq!(pick_target::<i32>(&[], Some(1)), None);
    }
}

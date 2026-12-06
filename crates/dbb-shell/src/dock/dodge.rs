//! The rule of an auto-hiding dock (`dock.space = autohide`, docs/shell-design.md 4): **the dock hides only while the
//! front window of its own monitor covers its area.** The front window of a monitor is the foreground (focused) window
//! when that one is on the monitor; for a monitor the focus is not on, it is the window that was last active there
//! (the front app of the monitor in the apps model, `Model::front_on`; not the top of the z-order, where a small
//! always-on-top window would be taken for it), so a hidden dock stays hidden while its app is still maximised, whoever
//! has the focus. It stays where it is when other windows sit behind the front one, when the desktop or the Start menu
//! has the focus on its monitor, and when its monitor has no window.
//!
//! This module is the judgment, free of state: [`classify`] turns the facts read about the foreground window into a
//! [`Front`], [`Fronts`] holds it with the front window of each monitor and [`judge`] says whether the front of one
//! monitor covers the glass of its dock. [`read`] reads the facts (the system calls). Nothing
//! here wakes up by itself: the fullscreen watcher's foreground hooks (`dbb_win::backdrop::fullscreen`,
//! [`Scope::Foreground`](dbb_win::backdrop::win_events::Scope)) and the apps tracker (a tracked window of any monitor
//! that is minimised, closed, hidden or moved) post `WM_APP_FOREGROUND` and the app reads once per message.
//!
//! What the hooks hear: a foreground change, the foreground window's show, hide, minimise, restore, cloak and uncloak,
//! and the **end** of its move or resize (`EVENT_SYSTEM_MOVESIZEEND`). No `EVENT_OBJECT_LOCATIONCHANGE` (owner decision,
//! idle): a window dragged over the dock hides it when it is dropped. A maximise or snap without a move/size loop
//! (caption button, Win+Up, Win+arrows) sends none of these events, but the shell hook window of the apps tracker hears
//! `HSHELL_GETMINRECT` / `HSHELL_MONITORCHANGED` for it and posts `WM_APP_FOREGROUND` (and a second read 50 ms later, the
//! rectangle may not be final yet). Known gap: a window moved or resized by program (`SetWindowPos` from the app itself,
//! a window manager tool) says nothing, and the dock follows at the next foreground event.
//!
//! The **root owner** counts too: a Save As or Properties dialog of a maximised app has the focus while the app's own
//! window covers the dock, so the dock stays down. And the host of Alt+Tab and Task View is not "the desktop has the
//! focus": switching apps leaves the dock as it is.

use windows::Win32::{
    System::Threading::GetCurrentProcessId,
    UI::WindowsAndMessaging::{
        GetAncestor, GetForegroundWindow, GetWindowThreadProcessId, IsIconic, GA_ROOTOWNER,
    },
};

use crate::bar::Rect;

/// What was read about a window: is it on the screen, and where.
#[derive(Clone, Copy, Debug)]
pub struct Shown {
    /// Visible, not minimised and not cloaked.
    pub on_screen: bool,
    /// Its extended frame bounds (the visible frame, without the invisible resize border); `None` when it is gone.
    pub frame: Option<Rect>,
}

/// What was read about the foreground window.
#[derive(Clone, Copy, Debug)]
pub struct Facts<'a> {
    /// The window belongs to this process: a bar, a menu, a popover.
    pub ours: bool,
    /// Visible, not minimised and not cloaked.
    pub on_screen: bool,
    pub class: &'a str,
    /// Its extended frame bounds (the visible frame, without the invisible resize border); `None` when it is gone.
    pub frame: Option<Rect>,
    /// Its root owner when that is another window (a dialog of an app); `None` for a window that owns itself.
    pub owner: Option<Shown>,
}

/// The foreground window as the rule sees it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Front {
    /// Nothing known (before the first read), no foreground window for a moment, a window of ours (a menu or a popover
    /// has the focus: the dock keeps what it is doing), the Alt+Tab or Task View host, or a window that is gone: the
    /// docks keep their state.
    #[default]
    Keep,
    /// No window that can cover a dock has the focus: the desktop, the Start menu or another shell surface, a minimised,
    /// hidden or cloaked window.
    Clear,
    /// An app window with this frame has the focus; `owner` is the frame of the window that owns it while that one is on
    /// the screen (a dialog's app window): the dock is covered when either one touches its glass.
    Window { frame: Rect, owner: Option<Rect> },
}

#[cfg(test)]
impl Front {
    /// An app window without an owner on the screen.
    pub const fn window(frame: Rect) -> Self {
        Front::Window { frame, owner: None }
    }
}

/// [`Facts`] to [`Front`].
pub fn classify(f: &Facts) -> Front {
    if f.ours || dbb_win::backdrop::fullscreen::is_task_switcher_class(f.class) {
        return Front::Keep;
    }
    if !f.on_screen || dbb_win::backdrop::fullscreen::is_shell_class(f.class) {
        return Front::Clear;
    }
    let owner = f.owner.filter(|o| o.on_screen).and_then(|o| o.frame);
    f.frame
        .map_or(Front::Keep, |frame| Front::Window { frame, owner })
}

/// The front window of one monitor that does not have the focus: the app window that was last active there (not
/// minimised), from the apps model.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Behind {
    /// The monitor's rectangle (as `monitors::enumerate` gives it).
    pub monitor: Rect,
    /// The window's frame bounds.
    pub frame: Rect,
}

/// What one reading says: the foreground window and the front window of every monitor. Each dock is judged against the
/// front of its own monitor ([`judge`]).
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Fronts {
    pub foreground: Front,
    /// The handle of the foreground window when `foreground` is a [`Front::Window`], else 0 (also in readings made
    /// without a system call, the tests'). A later `Keep` reading asks whether it still exists: a window closed while a
    /// menu of ours had the focus must not go on covering the dock.
    pub window: isize,
    /// Where a [`Front::Clear`] focus is (the Start flyout, a taskbar): the docks on the monitors it touches are shown.
    /// `None` (the desktop, a window that is minimised, hidden or cloaked): the focus says nothing about a monitor.
    pub clear_at: Option<Rect>,
    /// The front (last active) app window of each monitor that has one.
    pub behind: Vec<Behind>,
}

#[cfg(test)]
impl Fronts {
    /// Only the foreground window, no other window known.
    pub fn of(foreground: Front) -> Self {
        Fronts {
            foreground,
            ..Fronts::default()
        }
    }

    /// An app window without an owner has the focus; `behind` are the fronts of the monitors.
    pub fn window(frame: Rect) -> Self {
        Self::of(Front::window(frame))
    }
}

/// `Facts` of the foreground window and the fronts of the monitors to [`Fronts`].
pub fn assemble(f: &Facts, behind: Vec<Behind>) -> Fronts {
    let foreground = classify(f);
    // The desktop windows span every monitor: their frame says nothing about where the focus is.
    let clear_at =
        (foreground == Front::Clear && f.on_screen && !matches!(f.class, "Progman" | "WorkerW"))
            .then_some(f.frame)
            .flatten();
    Fronts {
        foreground,
        window: 0,
        clear_at,
        behind,
    }
}

/// Does the front window of the dock's monitor cover the dock whose glass is `glass` (screen pixels, at rest, not
/// magnified) on `monitor`? `None`: the reading says nothing, the dock keeps what it has.
///
/// The foreground window is the front of every monitor it touches (a window that spans two counts for the dock it
/// touches, a dialog counts through its owner), and a [`Front::Clear`] focus that is at this monitor shows the dock.
/// For a monitor the focus is not on, the front is its last active app window ([`Behind`]): a hidden dock stays hidden
/// while the app that hid it is still maximised there, whoever has the focus. No window on the monitor: shown.
///
/// Edge, left as it is: a focused window that pokes a few pixels into another monitor touches that monitor, so it is
/// judged there as the front (and misses that dock's glass), instead of that monitor's own front window.
pub fn judge(fronts: &Fronts, glass: Rect, monitor: Rect) -> Option<bool> {
    let touches = |r: &Rect| r.intersect(&monitor).is_some();
    match fronts.foreground {
        Front::Keep => return None,
        Front::Window { frame, owner } if touches(&frame) || owner.is_some_and(|o| touches(&o)) => {
            return Some(
                frame.intersect(&glass).is_some()
                    || owner.is_some_and(|o| o.intersect(&glass).is_some()),
            );
        }
        Front::Clear if fronts.clear_at.is_some_and(|r| touches(&r)) => return Some(false),
        _ => {}
    }
    Some(
        fronts
            .behind
            .iter()
            .any(|b| b.monitor == monitor && b.frame.intersect(&glass).is_some()),
    )
}

/// What the system says about `h`.
fn shown(h: isize) -> Shown {
    let hwnd = windows::Win32::Foundation::HWND(h as *mut _);
    // SAFETY: plain window queries on a handle that may have gone away (they then fail).
    let iconic = unsafe { IsIconic(hwnd) }.as_bool();
    Shown {
        on_screen: dbb_win::window::is_visible(hwnd)
            && !iconic
            && !dbb_win::window::is_cloaked(hwnd),
        frame: dbb_win::backdrop::windows_set::frame_bounds(h)
            .or_else(|| dbb_win::backdrop::windows_set::window_rect(h)),
    }
}

/// Reads the foreground window now (a handful of calls; once per `WM_APP_FOREGROUND`). `behind` is the front window of
/// each monitor that has one, which the caller read once for this event (`fullscreen::Reading::behind`: the first window
/// of the monitor in the apps model's activation order that is on the screen with a frame; no walk of the z-order, so an
/// always-on-top window such as picture in picture is the front of a monitor only when it was the last one active there).
/// A window of ours, the Alt+Tab host or no foreground window at all gives a [`Front::Keep`] reading that still carries
/// the fronts of the monitors.
pub fn read(behind: Vec<Behind>) -> Fronts {
    // SAFETY: plain window queries on handles that may have gone away (they then fail).
    let (fg, root, pid) = unsafe {
        let fg = GetForegroundWindow();
        if fg.0.is_null() {
            return Fronts {
                behind,
                ..Fronts::default()
            };
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(fg, Some(&mut pid));
        (fg, GetAncestor(fg, GA_ROOTOWNER), pid)
    };
    let h = fg.0 as isize;
    let class = dbb_win::backdrop::windows_set::class_name(h);
    let me = shown(h);
    let owner = (!root.0.is_null() && root != fg).then(|| shown(root.0 as isize));
    // SAFETY: no preconditions.
    let ours = pid == unsafe { GetCurrentProcessId() };
    let facts = Facts {
        ours,
        on_screen: me.on_screen,
        class: &class,
        frame: me.frame,
        owner,
    };
    let mut fronts = assemble(&facts, behind);
    if matches!(fronts.foreground, Front::Window { .. }) {
        fronts.window = h;
    }
    log::debug!(
        "dock cover: foreground {class:?} (owner {:?}) -> {fronts:?}",
        owner.map(|o| o.frame)
    );
    fronts
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(l: i32, t: i32, rr: i32, b: i32) -> Rect {
        Rect {
            left: l,
            top: t,
            right: rr,
            bottom: b,
        }
    }

    /// A 2560x1440 monitor at the origin and the glass of its dock at rest (a pill near the bottom edge).
    const GLASS: Rect = Rect {
        left: 900,
        top: 1290,
        right: 1660,
        bottom: 1400,
    };

    fn app(frame: Rect) -> Facts<'static> {
        Facts {
            ours: false,
            on_screen: true,
            class: "Chrome_WidgetWin_1",
            frame: Some(frame),
            owner: None,
        }
    }

    /// A dialog (`frame`) of an app window (`owner`, on screen or not).
    fn dialog(frame: Rect, owner: Rect, on_screen: bool) -> Facts<'static> {
        Facts {
            owner: Some(Shown {
                on_screen,
                frame: Some(owner),
            }),
            ..app(frame)
        }
    }

    /// The monitor of `GLASS`, and a monitor left of it (B) and one right of it (C), each with the glass of its dock.
    const MON_A: Rect = Rect {
        left: 0,
        top: 0,
        right: 2560,
        bottom: 1440,
    };
    const MON_B: Rect = Rect {
        left: -2560,
        top: 0,
        right: 0,
        bottom: 1440,
    };
    const MON_C: Rect = Rect {
        left: 2560,
        top: 0,
        right: 5120,
        bottom: 1440,
    };
    const GLASS_B: Rect = Rect {
        left: -1660,
        top: 1290,
        right: -900,
        bottom: 1400,
    };
    const GLASS_C: Rect = Rect {
        left: 3460,
        top: 1290,
        right: 4220,
        bottom: 1400,
    };

    /// The verdict for the dock of monitor A when only the foreground window is known.
    fn verdict(f: Facts) -> Option<bool> {
        judge(&assemble(&f, Vec::new()), GLASS, MON_A)
    }

    fn behind(monitor: Rect, frame: Rect) -> Behind {
        Behind { monitor, frame }
    }

    fn start(frame: Rect) -> Facts<'static> {
        Facts {
            class: "Windows.UI.Core.CoreWindow",
            ..app(frame)
        }
    }

    fn desktop() -> Facts<'static> {
        Facts {
            class: "Progman",
            ..app(r(-2560, 0, 2560, 1440))
        }
    }

    #[test]
    fn a_focused_window_over_the_dock_hides_it() {
        assert_eq!(verdict(app(r(0, 0, 2560, 1440))), Some(true), "maximised");
        assert_eq!(
            verdict(app(r(800, 1000, 1800, 1350))),
            Some(true),
            "a floating window over the glass"
        );
        assert_eq!(
            verdict(app(r(1600, 1390, 2000, 1440))),
            Some(true),
            "only the corner of the glass"
        );
    }

    #[test]
    fn a_focused_window_that_misses_the_glass_leaves_it_visible() {
        assert_eq!(
            verdict(app(r(0, 0, 2560, 1280))),
            Some(false),
            "ends above the glass"
        );
        assert_eq!(
            verdict(app(r(0, 1000, 900, 1440))),
            Some(false),
            "touches the glass edge only"
        );
        assert_eq!(
            verdict(app(r(1660, 1000, 2560, 1440))),
            Some(false),
            "beside it"
        );
        // The invisible resize border is not in the frame bounds: a window whose visible frame ends above the glass.
        assert_eq!(verdict(app(r(0, 0, 2560, 1290))), Some(false));
    }

    #[test]
    fn a_focused_window_on_the_other_monitor_with_nothing_behind_leaves_it_visible() {
        assert_eq!(verdict(app(r(-2560, 0, 0, 1440))), Some(false));
        assert_eq!(verdict(app(r(2560, 0, 5120, 1440))), Some(false));
    }

    #[test]
    fn a_window_that_spans_both_monitors_counts_for_the_dock_it_touches() {
        let f = Fronts::window(r(-1000, 0, 1000, 1440));
        assert_eq!(verdict(app(r(-1000, 0, 1000, 1440))), Some(true));
        assert_eq!(judge(&f, r(-1500, 1290, -500, 1400), MON_B), Some(true));
        assert_eq!(judge(&f, r(2000, 1290, 2500, 1400), MON_A), Some(false));
    }

    #[test]
    fn a_hidden_dock_stays_hidden_while_its_app_is_maximised_and_the_focus_is_on_the_other_monitor()
    {
        // The owner's report: focus on B (maximised app), the app on A is still maximised (A's front, not focused).
        let fronts = Fronts {
            behind: vec![behind(MON_A, MON_A), behind(MON_B, MON_B)],
            ..Fronts::window(MON_B)
        };
        assert_eq!(
            judge(&fronts, GLASS, MON_A),
            Some(true),
            "dock A stays hidden"
        );
        assert_eq!(
            judge(&fronts, GLASS_B, MON_B),
            Some(true),
            "dock B: judged by its focused window"
        );
        // B's focused window is small and misses the glass: dock B shows, A is still covered.
        let small = Fronts {
            behind: fronts.behind.clone(),
            ..Fronts::window(r(-2000, 100, -1000, 800))
        };
        assert_eq!(judge(&small, GLASS_B, MON_B), Some(false));
        assert_eq!(judge(&small, GLASS, MON_A), Some(true));
        // A's front is a window that misses the glass: dock A shows.
        let above = Fronts {
            behind: vec![behind(MON_A, r(0, 0, 2560, 1280))],
            ..Fronts::window(MON_B)
        };
        assert_eq!(judge(&above, GLASS, MON_A), Some(false));
    }

    #[test]
    fn the_desktop_focused_on_one_monitor_leaves_the_other_dock_to_its_own_front_window() {
        // Desktop (or its icons) focused with B's dock covered by a maximised app and A's desktop in view.
        let f = assemble(&desktop(), vec![behind(MON_B, MON_B)]);
        assert_eq!(
            f.clear_at, None,
            "the desktop windows span every monitor: no place"
        );
        assert_eq!(
            judge(&f, GLASS, MON_A),
            Some(false),
            "A: nothing in front, shown"
        );
        assert_eq!(
            judge(&f, GLASS_B, MON_B),
            Some(true),
            "B: its app is still maximised"
        );
    }

    #[test]
    fn start_focused_on_one_monitor_shows_that_dock_and_not_the_others() {
        // The Start flyout is on A while A and B both have a maximised app.
        let flyout = start(r(800, 300, 1800, 1300));
        let f = assemble(&flyout, vec![behind(MON_A, MON_A), behind(MON_B, MON_B)]);
        assert_eq!(f.foreground, Front::Clear);
        assert_eq!(f.clear_at, Some(r(800, 300, 1800, 1300)));
        assert_eq!(
            judge(&f, GLASS, MON_A),
            Some(false),
            "Start on A: dock A visible although A's app is maximised"
        );
        assert_eq!(judge(&f, GLASS_B, MON_B), Some(true), "B: still covered");
    }

    #[test]
    fn a_front_window_that_is_minimised_or_closed_reveals_the_dock() {
        // The fronts are read again after the minimise or close: the window is no longer among them.
        let gone = Fronts {
            behind: Vec::new(),
            ..Fronts::window(MON_B)
        };
        assert_eq!(judge(&gone, GLASS, MON_A), Some(false));
        // The foreground window itself minimised on A: it says nothing, A's next window decides.
        let f = assemble(
            &Facts {
                on_screen: false,
                ..app(MON_A)
            },
            vec![behind(MON_A, r(0, 0, 800, 600))],
        );
        assert_eq!(f.foreground, Front::Clear);
        assert_eq!(judge(&f, GLASS, MON_A), Some(false));
        let still = assemble(
            &Facts {
                on_screen: false,
                ..app(MON_A)
            },
            vec![behind(MON_A, MON_A)],
        );
        assert_eq!(
            judge(&still, GLASS, MON_A),
            Some(true),
            "another maximised window below it keeps the dock hidden"
        );
    }

    #[test]
    fn a_dialog_on_the_focused_monitor_covers_through_its_owner_on_another() {
        // A dialog on B owned by the app maximised on A: dock A is judged by the owner, dock B by the dialog.
        let f = assemble(&dialog(r(-1800, 300, -800, 900), MON_A, true), Vec::new());
        assert_eq!(judge(&f, GLASS, MON_A), Some(true));
        assert_eq!(judge(&f, GLASS_B, MON_B), Some(false));
    }

    #[test]
    fn with_a_dock_on_every_monitor_each_one_is_judged_against_the_front_window_of_its_own_monitor()
    {
        // Three monitors B | A | C; the focus is maximised on B; A has a maximised app behind it, C has none.
        let fronts = Fronts {
            behind: vec![behind(MON_A, MON_A)],
            ..Fronts::window(MON_B)
        };
        assert_eq!(
            judge(&fronts, GLASS, MON_A),
            Some(true),
            "A: its maximised app"
        );
        assert_eq!(
            judge(&fronts, GLASS_B, MON_B),
            Some(true),
            "B: the focused window"
        );
        assert_eq!(
            judge(&fronts, GLASS_C, MON_C),
            Some(false),
            "C: nothing in front"
        );
        // Focus on C, a floating window that misses the glass; A and B keep their covers.
        let fronts = Fronts {
            behind: vec![behind(MON_A, MON_A), behind(MON_B, MON_B)],
            ..Fronts::window(r(3000, 100, 4000, 800))
        };
        assert_eq!(judge(&fronts, GLASS, MON_A), Some(true));
        assert_eq!(judge(&fronts, GLASS_B, MON_B), Some(true));
        assert_eq!(judge(&fronts, GLASS_C, MON_C), Some(false));
    }

    #[test]
    fn a_window_of_ours_or_nothing_known_says_nothing_to_any_dock() {
        let ours = Fronts {
            behind: vec![behind(MON_A, MON_A)],
            ..Fronts::of(Front::Keep)
        };
        assert_eq!(judge(&ours, GLASS, MON_A), None);
        assert_eq!(judge(&Fronts::default(), GLASS_B, MON_B), None);
    }

    #[test]
    fn a_small_always_on_top_window_does_not_make_the_dock_show() {
        // A picture-in-picture window on A that misses the glass sits above the maximised app, focus on B. The front of A
        // is the app that was last active there (the apps model), not the top of the z-order: dock A stays hidden.
        let fronts = Fronts {
            behind: vec![behind(MON_A, MON_A)],
            ..Fronts::window(r(-2000, 100, -1000, 800))
        };
        assert_eq!(judge(&fronts, GLASS, MON_A), Some(true));
        // The same when the focus is on a window of the desktop or on the Start flyout of the other monitor.
        let f = assemble(
            &start(r(-1800, 300, -800, 1300)),
            vec![behind(MON_A, MON_A)],
        );
        assert_eq!(judge(&f, GLASS, MON_A), Some(true));
    }

    #[test]
    fn windows_behind_the_dock_do_not_matter_only_the_focused_one_is_judged() {
        // Other, inactive windows are never read: a focused window above the glass is all the rule sees.
        assert_eq!(verdict(app(r(100, 100, 700, 600))), Some(false));
    }

    #[test]
    fn the_desktop_start_and_the_shell_never_cover() {
        for class in [
            "Progman",
            "WorkerW",
            "Shell_TrayWnd",
            "Shell_SecondaryTrayWnd",
            "Windows.UI.Core.CoreWindow",
            "TopLevelWindowForOverflowXamlIsland",
            "NotifyIconOverflowWindow",
        ] {
            let f = Facts {
                class,
                ..app(r(0, 0, 2560, 1440))
            };
            assert_eq!(classify(&f), Front::Clear, "{class}");
            assert_eq!(
                verdict(f),
                Some(false),
                "{class}: fullscreen-sized and still no cover"
            );
        }
    }

    #[test]
    fn the_new_shell_surfaces_never_cover_either() {
        for class in [
            "ControlCenterWindow",
            "Shell_InputSwitchTopLevelWindow",
            "ForegroundStaging",
        ] {
            assert_eq!(
                classify(&Facts {
                    class,
                    ..app(r(0, 0, 2560, 1440))
                }),
                Front::Clear,
                "{class}"
            );
        }
    }

    #[test]
    fn alt_tab_and_task_view_keep_the_state() {
        for class in [
            "XamlExplorerHostIslandWindow",
            "MultitaskingViewFrame",
            "TaskSwitcherWnd",
        ] {
            let f = Facts {
                class,
                ..app(r(0, 0, 2560, 1440))
            };
            assert_eq!(classify(&f), Front::Keep, "{class}");
            assert_eq!(
                verdict(f),
                None,
                "{class}: the dock does not move while switching"
            );
        }
    }

    #[test]
    fn a_dialog_of_a_maximised_app_keeps_the_dock_down() {
        // A small dialog above the glass, owned by a maximised window: covered through the owner.
        let f = dialog(r(900, 300, 1700, 900), r(0, 0, 2560, 1440), true);
        assert_eq!(
            classify(&f),
            Front::Window {
                frame: r(900, 300, 1700, 900),
                owner: Some(r(0, 0, 2560, 1440))
            }
        );
        assert_eq!(verdict(f), Some(true));
        // The dialog itself over the glass counts when its owner is elsewhere.
        assert_eq!(
            verdict(dialog(r(800, 1000, 1800, 1350), r(0, 0, 500, 500), true)),
            Some(true)
        );
        // Neither touches the glass: shown.
        assert_eq!(
            verdict(dialog(r(900, 300, 1700, 900), r(0, 0, 2560, 1280), true)),
            Some(false)
        );
    }

    #[test]
    fn an_owner_that_is_not_on_screen_does_not_count() {
        // A dialog whose owner is minimised or hidden: only the dialog is judged.
        let f = dialog(r(900, 300, 1700, 900), r(0, 0, 2560, 1440), false);
        assert_eq!(classify(&f), Front::window(r(900, 300, 1700, 900)));
        assert_eq!(verdict(f), Some(false));
        // An owner without a frame is no owner.
        let f = Facts {
            owner: Some(Shown {
                on_screen: true,
                frame: None,
            }),
            ..app(r(900, 300, 1700, 900))
        };
        assert_eq!(classify(&f), Front::window(r(900, 300, 1700, 900)));
    }

    #[test]
    fn a_minimised_hidden_or_cloaked_window_does_not_cover() {
        let f = Facts {
            on_screen: false,
            ..app(r(0, 0, 2560, 1440))
        };
        assert_eq!(classify(&f), Front::Clear);
        assert_eq!(verdict(f), Some(false));
    }

    #[test]
    fn our_own_window_or_no_window_keeps_the_state() {
        let ours = Facts {
            ours: true,
            ..app(r(0, 0, 2560, 1440))
        };
        assert_eq!(classify(&ours), Front::Keep);
        assert_eq!(verdict(ours), None);
        // A window of ours is ours even when it is hidden or has a shell class.
        assert_eq!(
            classify(&Facts {
                ours: true,
                on_screen: false,
                ..app(GLASS)
            }),
            Front::Keep
        );
        // A window that is gone has no frame.
        assert_eq!(
            classify(&Facts {
                frame: None,
                ..app(GLASS)
            }),
            Front::Keep
        );
        assert_eq!(
            classify(&Facts {
                ours: true,
                class: "XamlExplorerHostIslandWindow",
                ..app(GLASS)
            }),
            Front::Keep
        );
        assert_eq!(
            judge(&Fronts::default(), GLASS, MON_A),
            None,
            "nothing read yet"
        );
    }

    #[test]
    fn a_frame_without_area_covers_nothing() {
        assert_eq!(verdict(app(r(1000, 1300, 1000, 1300))), Some(false));
    }
}

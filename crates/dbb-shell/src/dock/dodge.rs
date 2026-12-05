//! The rule of an auto-hiding dock (`dock.space = autohide`, docs/shell-design.md 4): **the dock hides only while the
//! foreground (focused) window covers its area on the same monitor.** It stays where it is when other windows sit
//! behind it, when the desktop or the Start menu has the focus, and when the focused window is on the other monitor.
//!
//! This module is the judgment, free of state: [`classify`] turns the facts read about the foreground window into a
//! [`Front`]; [`judge`] says whether that front covers the glass of one dock. [`read`] reads the facts (the system
//! calls). Nothing here wakes up by itself: the fullscreen watcher's foreground hooks (`dbb_win::backdrop::fullscreen`,
//! [`Scope::Foreground`](dbb_win::backdrop::win_events::Scope)) post `WM_APP_FOREGROUND` and the app reads the
//! foreground window once per message.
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
    UI::WindowsAndMessaging::{GetAncestor, GetForegroundWindow, GetWindowThreadProcessId, IsIconic, GA_ROOTOWNER},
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
    f.frame.map_or(Front::Keep, |frame| Front::Window { frame, owner })
}

/// Does the foreground window cover the dock whose glass is `glass` (screen pixels, at rest, not magnified)? `None`: the
/// front says nothing, the dock keeps what it has. The glass lies on the dock's monitor, so a window on the other
/// monitor never touches it; a window that spans both counts for the dock it touches.
pub fn judge(front: Front, glass: Rect) -> Option<bool> {
    match front {
        Front::Keep => None,
        Front::Clear => Some(false),
        Front::Window { frame, owner } => Some(frame.intersect(&glass).is_some() || owner.is_some_and(|o| o.intersect(&glass).is_some())),
    }
}

/// What the system says about `h`.
fn shown(h: isize) -> Shown {
    let hwnd = windows::Win32::Foundation::HWND(h as *mut _);
    // SAFETY: plain window queries on a handle that may have gone away (they then fail).
    let iconic = unsafe { IsIconic(hwnd) }.as_bool();
    Shown {
        on_screen: dbb_win::window::is_visible(hwnd) && !iconic && !dbb_win::window::is_cloaked(hwnd),
        frame: dbb_win::backdrop::windows_set::frame_bounds(h).or_else(|| dbb_win::backdrop::windows_set::window_rect(h)),
    }
}

/// Reads the foreground window now (a handful of calls; once per `WM_APP_FOREGROUND`).
pub fn read() -> Front {
    // SAFETY: plain window queries on handles that may have gone away (they then fail).
    let (fg, root, pid) = unsafe {
        let fg = GetForegroundWindow();
        if fg.0.is_null() {
            return Front::Keep;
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
    let front = classify(&Facts { ours, on_screen: me.on_screen, class: &class, frame: me.frame, owner });
    log::debug!("dock cover: foreground {class:?} (owner {:?}) -> {front:?}", owner.map(|o| o.frame));
    front
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(l: i32, t: i32, rr: i32, b: i32) -> Rect {
        Rect { left: l, top: t, right: rr, bottom: b }
    }

    /// A 2560x1440 monitor at the origin and the glass of its dock at rest (a pill near the bottom edge).
    const GLASS: Rect = Rect { left: 900, top: 1290, right: 1660, bottom: 1400 };

    fn app(frame: Rect) -> Facts<'static> {
        Facts { ours: false, on_screen: true, class: "Chrome_WidgetWin_1", frame: Some(frame), owner: None }
    }

    /// A dialog (`frame`) of an app window (`owner`, on screen or not).
    fn dialog(frame: Rect, owner: Rect, on_screen: bool) -> Facts<'static> {
        Facts { owner: Some(Shown { on_screen, frame: Some(owner) }), ..app(frame) }
    }

    fn verdict(f: Facts) -> Option<bool> {
        judge(classify(&f), GLASS)
    }

    #[test]
    fn a_focused_window_over_the_dock_hides_it() {
        assert_eq!(verdict(app(r(0, 0, 2560, 1440))), Some(true), "maximised");
        assert_eq!(verdict(app(r(800, 1000, 1800, 1350))), Some(true), "a floating window over the glass");
        assert_eq!(verdict(app(r(1600, 1390, 2000, 1440))), Some(true), "only the corner of the glass");
    }

    #[test]
    fn a_focused_window_that_misses_the_glass_leaves_it_visible() {
        assert_eq!(verdict(app(r(0, 0, 2560, 1280))), Some(false), "ends above the glass");
        assert_eq!(verdict(app(r(0, 1000, 900, 1440))), Some(false), "touches the glass edge only");
        assert_eq!(verdict(app(r(1660, 1000, 2560, 1440))), Some(false), "beside it");
        // The invisible resize border is not in the frame bounds: a window whose visible frame ends above the glass.
        assert_eq!(verdict(app(r(0, 0, 2560, 1290))), Some(false));
    }

    #[test]
    fn a_focused_window_on_the_other_monitor_leaves_it_visible() {
        assert_eq!(verdict(app(r(-2560, 0, 0, 1440))), Some(false));
        assert_eq!(verdict(app(r(2560, 0, 5120, 1440))), Some(false));
    }

    #[test]
    fn a_window_that_spans_both_monitors_counts_for_the_dock_it_touches() {
        assert_eq!(verdict(app(r(-1000, 0, 1000, 1440))), Some(true));
        assert_eq!(judge(Front::window(r(-1000, 0, 1000, 1440)), r(-1500, 1290, -500, 1400)), Some(true));
        assert_eq!(judge(Front::window(r(-1000, 0, 1000, 1440)), r(2000, 1290, 2500, 1400)), Some(false));
    }

    #[test]
    fn with_a_dock_on_every_monitor_each_one_is_judged_on_its_own_monitor() {
        // Monitor A 0..2560, monitor B left of it, -2560..0; the focused window is maximised on B.
        let (glass_a, glass_b) = (r(900, 1290, 1660, 1400), r(-1660, 1290, -900, 1400));
        let front = Front::window(r(-2560, 0, 0, 1440));
        assert_eq!(judge(front, glass_a), Some(false), "the dock of the other monitor stays");
        assert_eq!(judge(front, glass_b), Some(true));
    }

    #[test]
    fn windows_behind_the_dock_do_not_matter_only_the_focused_one_is_judged() {
        // Other, inactive windows are never read: a focused window above the glass is all the rule sees.
        assert_eq!(verdict(app(r(100, 100, 700, 600))), Some(false));
    }

    #[test]
    fn the_desktop_start_and_the_shell_never_cover() {
        for class in ["Progman", "WorkerW", "Shell_TrayWnd", "Shell_SecondaryTrayWnd", "Windows.UI.Core.CoreWindow", "TopLevelWindowForOverflowXamlIsland", "NotifyIconOverflowWindow"] {
            let f = Facts { class, ..app(r(0, 0, 2560, 1440)) };
            assert_eq!(classify(&f), Front::Clear, "{class}");
            assert_eq!(verdict(f), Some(false), "{class}: fullscreen-sized and still no cover");
        }
    }

    #[test]
    fn the_new_shell_surfaces_never_cover_either() {
        for class in ["ControlCenterWindow", "Shell_InputSwitchTopLevelWindow", "ForegroundStaging"] {
            assert_eq!(classify(&Facts { class, ..app(r(0, 0, 2560, 1440)) }), Front::Clear, "{class}");
        }
    }

    #[test]
    fn alt_tab_and_task_view_keep_the_state() {
        for class in ["XamlExplorerHostIslandWindow", "MultitaskingViewFrame", "TaskSwitcherWnd"] {
            let f = Facts { class, ..app(r(0, 0, 2560, 1440)) };
            assert_eq!(classify(&f), Front::Keep, "{class}");
            assert_eq!(verdict(f), None, "{class}: the dock does not move while switching");
        }
    }

    #[test]
    fn a_dialog_of_a_maximised_app_keeps_the_dock_down() {
        // A small dialog above the glass, owned by a maximised window: covered through the owner.
        let f = dialog(r(900, 300, 1700, 900), r(0, 0, 2560, 1440), true);
        assert_eq!(classify(&f), Front::Window { frame: r(900, 300, 1700, 900), owner: Some(r(0, 0, 2560, 1440)) });
        assert_eq!(verdict(f), Some(true));
        // The dialog itself over the glass counts when its owner is elsewhere.
        assert_eq!(verdict(dialog(r(800, 1000, 1800, 1350), r(0, 0, 500, 500), true)), Some(true));
        // Neither touches the glass: shown.
        assert_eq!(verdict(dialog(r(900, 300, 1700, 900), r(0, 0, 2560, 1280), true)), Some(false));
    }

    #[test]
    fn an_owner_that_is_not_on_screen_does_not_count() {
        // A dialog whose owner is minimised or hidden: only the dialog is judged.
        let f = dialog(r(900, 300, 1700, 900), r(0, 0, 2560, 1440), false);
        assert_eq!(classify(&f), Front::window(r(900, 300, 1700, 900)));
        assert_eq!(verdict(f), Some(false));
        // An owner without a frame is no owner.
        let f = Facts { owner: Some(Shown { on_screen: true, frame: None }), ..app(r(900, 300, 1700, 900)) };
        assert_eq!(classify(&f), Front::window(r(900, 300, 1700, 900)));
    }

    #[test]
    fn a_minimised_hidden_or_cloaked_window_does_not_cover() {
        let f = Facts { on_screen: false, ..app(r(0, 0, 2560, 1440)) };
        assert_eq!(classify(&f), Front::Clear);
        assert_eq!(verdict(f), Some(false));
    }

    #[test]
    fn our_own_window_or_no_window_keeps_the_state() {
        let ours = Facts { ours: true, ..app(r(0, 0, 2560, 1440)) };
        assert_eq!(classify(&ours), Front::Keep);
        assert_eq!(verdict(ours), None);
        // A window of ours is ours even when it is hidden or has a shell class.
        assert_eq!(classify(&Facts { ours: true, on_screen: false, ..app(GLASS) }), Front::Keep);
        // A window that is gone has no frame.
        assert_eq!(classify(&Facts { frame: None, ..app(GLASS) }), Front::Keep);
        assert_eq!(classify(&Facts { ours: true, class: "XamlExplorerHostIslandWindow", ..app(GLASS) }), Front::Keep);
        assert_eq!(judge(Front::default(), GLASS), None, "nothing read yet");
    }

    #[test]
    fn a_frame_without_area_covers_nothing() {
        assert_eq!(verdict(app(r(1000, 1300, 1000, 1300))), Some(false));
    }
}

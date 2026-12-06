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
mod tests;

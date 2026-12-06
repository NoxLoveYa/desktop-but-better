//! What a click on a dock icon does (docs/window-switching.md 2.3). [`decide`] is the whole table as one pure function
//! of ([`ClickInput`]): state, modifiers and button in, [`ClickAction`] out. [`ClickInput::read`] gathers the state on the
//! UI thread while the click is handled; the dock wires the input (WS-G), [`super::launch::run`] performs the action.

use dbb_config::MultiWindowClick;

use super::{focus, AppInfo, Hwnd, WindowInfo};

/// The mouse button of a click on an icon.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Left,
    Middle,
}

/// One live window of the app, as the table sees it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LiveWindow {
    pub hwnd: Hwnd,
    pub minimized: bool,
}

/// Everything [`decide`] reads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClickInput {
    pub button: Button,
    /// `MK_SHIFT` of the mouse message.
    pub shift: bool,
    /// `MK_CONTROL` of the mouse message.
    pub ctrl: bool,
    /// The app's windows, most recent first, probed at the click; dead, hidden and cloaked ones are not here.
    pub windows: Vec<LiveWindow>,
    /// The same windows in the order they first appeared (Ctrl+click cycles in it).
    pub opened: Vec<Hwnd>,
    /// The app window that is in front: the root owner of the foreground window when it is one of `windows` (so a
    /// dialog in front is its owner in front).
    pub front: Option<Hwnd>,
    /// A launch is under way and its first window has not appeared.
    pub starting: bool,
    /// The item's target has a file path (the elevated start needs one).
    pub has_path: bool,
    /// `dock.multi_window_click`.
    pub mode: MultiWindowClick,
}

/// What a click does. `Launch`, `LaunchElevated`, `Activate`, `Minimize` and `MinimizeAll` are performed by
/// [`super::launch::run`]; `OpenList` is the dock's (the window list popover).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ClickAction {
    /// Start the target (a new instance when it already runs).
    Launch,
    /// Start the target as administrator (`runas`).
    LaunchElevated,
    /// Nothing: the app is starting, or the click has no meaning for this target.
    Ignore,
    /// Bring a window forward, restoring it first when it is minimised.
    Activate { hwnd: Hwnd, restore: bool },
    /// Minimise the window in front.
    Minimize(Hwnd),
    /// Minimise all the windows that are open.
    MinimizeAll(Vec<Hwnd>),
    /// Show the window list of the app; `front` is marked.
    OpenList {
        windows: Vec<LiveWindow>,
        front: Option<Hwnd>,
    },
}

/// The decision table of 2.3, rows tried in order.
pub fn decide(i: &ClickInput) -> ClickAction {
    let left = i.button == Button::Left;
    if left && i.ctrl && i.shift {
        return if i.has_path {
            ClickAction::LaunchElevated
        } else {
            log::debug!("dock click: Ctrl+Shift+click on a target without a path is ignored");
            ClickAction::Ignore
        };
    }
    if !left || i.shift {
        return ClickAction::Launch;
    }
    match i.windows.as_slice() {
        [] if i.starting => ClickAction::Ignore,
        [] => ClickAction::Launch,
        [w] if i.front == Some(w.hwnd) && !w.minimized => ClickAction::Minimize(w.hwnd),
        [w] => activate(w),
        windows if i.ctrl => cycle(i, windows),
        windows => several(i, windows),
    }
}

fn activate(w: &LiveWindow) -> ClickAction {
    ClickAction::Activate {
        hwnd: w.hwnd,
        restore: w.minimized,
    }
}

/// Ctrl+click on two or more windows: the window after the one in front in the order they opened, wrapping; the most
/// recent when none of them is in front.
fn cycle(i: &ClickInput, windows: &[LiveWindow]) -> ClickAction {
    let next = i
        .front
        .and_then(|f| i.opened.iter().position(|&h| h == f))
        .map(|at| i.opened[(at + 1) % i.opened.len()])
        .and_then(|h| windows.iter().find(|w| w.hwnd == h));
    activate(next.unwrap_or(&windows[0]))
}

/// Plain left click on two or more windows.
fn several(i: &ClickInput, windows: &[LiveWindow]) -> ClickAction {
    match i.mode {
        MultiWindowClick::List => ClickAction::OpenList {
            windows: windows.to_vec(),
            front: i.front,
        },
        MultiWindowClick::Recent => {
            let open: Vec<Hwnd> = windows
                .iter()
                .filter(|w| !w.minimized)
                .map(|w| w.hwnd)
                .collect();
            if i.front.is_some() && !open.is_empty() {
                ClickAction::MinimizeAll(open)
            } else {
                activate(&windows[0])
            }
        }
    }
}

/// The windows of an app that are still there, and the order they opened in. Pure: `live` and `front_root` are what
/// the system said at the click ([`focus::probe`], [`focus::front_root`]).
pub fn settle(
    windows: &[WindowInfo],
    live: impl Fn(Hwnd) -> focus::Live,
    front_root: Hwnd,
) -> (Vec<LiveWindow>, Vec<Hwnd>, Option<Hwnd>) {
    let mut kept: Vec<(u64, LiveWindow)> = windows
        .iter()
        .filter_map(|w| {
            let l = live(w.hwnd);
            l.usable().then_some((
                w.opened,
                LiveWindow {
                    hwnd: w.hwnd,
                    minimized: l.minimized,
                },
            ))
        })
        .collect();
    let recent: Vec<LiveWindow> = kept.iter().map(|(_, w)| *w).collect();
    kept.sort_by_key(|(opened, _)| *opened);
    let opened = kept.iter().map(|(_, w)| w.hwnd).collect();
    let front = recent.iter().find(|w| w.hwnd == front_root).map(|w| w.hwnd);
    (recent, opened, front)
}

impl ClickInput {
    /// Reads the state now, on the UI thread, while the click is handled: every window is probed again and the front
    /// window comes from `GetForegroundWindow`, not from the model (which follows the system asynchronously).
    pub fn read(
        app: Option<&AppInfo>,
        button: Button,
        shift: bool,
        ctrl: bool,
        has_path: bool,
        mode: MultiWindowClick,
    ) -> Self {
        let (windows, opened, front) = match app {
            Some(a) => settle(&a.windows, focus::probe, focus::front_root()),
            None => (Vec::new(), Vec::new(), None),
        };
        ClickInput {
            button,
            shift,
            ctrl,
            windows,
            opened,
            front,
            starting: app.is_some_and(|a| a.starting),
            has_path,
            mode,
        }
    }
}

#[cfg(test)]
mod tests;

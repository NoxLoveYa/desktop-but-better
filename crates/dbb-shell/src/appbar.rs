//! App-bar reservation (docs/shell-design.md 4.2, with the S1b findings of `spikes/appbar-probe/README.md`).
//!
//! Pure part: [`cut`] (the strip from explorer's `ABM_QUERYPOS` answer) and [`needs_setpos`]. OS part: [`AppBar`], one
//! registered bar window.
//!
//! Rules from S1b that this module keeps:
//! - A bar registers once (`ABM_NEW`) and then only moves with `ABM_QUERYPOS` + `ABM_SETPOS` (the dock's move to
//!   another monitor is that, 3 times faster than remove + add). No `ABM_REMOVE` before the window dies.
//! - `ABM_SETPOS` is sent only when the cut `QUERYPOS` answer differs from what was committed, so the
//!   notification burst after our own `SETPOS` does not start a loop.
//! - After `TaskbarCreated` explorer has forgotten every bar: [`AppBar::forget`] then place again (`ABM_NEW` first;
//!   `SETPOS` alone reserves nothing).
//! - Never `ABM_SETAUTOHIDEBAREX` here (S1b hazard).
//! - All calls are synchronous calls into explorer: skipped while its `Shell_TrayWnd` is hung.

use std::mem::size_of;

use windows::{
    Win32::{
        Foundation::{HWND, RECT},
        UI::{
            Shell::{
                SHAppBarMessage, ABE_BOTTOM, ABE_TOP, ABM_ACTIVATE, ABM_NEW, ABM_QUERYPOS, ABM_REMOVE, ABM_SETPOS,
                ABM_WINDOWPOSCHANGED, APPBARDATA,
            },
            WindowsAndMessaging::IsHungAppWindow,
        },
    },
};

use crate::bar::{Edge, Rect};
use crate::msgs::WM_APP_ABN;

/// `ABN_POSCHANGED`: the work area or another bar changed; lay out again.
pub const ABN_POSCHANGED: u32 = 1;
/// `ABN_FULLSCREENAPP`: `lParam` 1 = a fullscreen app opened on the bar's monitor, 0 = it closed.
pub const ABN_FULLSCREENAPP: u32 = 2;

/// The strip a bar of `thickness` takes from the rectangle explorer's `ABM_QUERYPOS` answered with: the top bar keeps
/// the top of it, the dock the bottom. The thickness is clamped to the answer.
pub fn cut(edge: Edge, queried: Rect, thickness: i32) -> Rect {
    let t = thickness.clamp(0, queried.height().max(0));
    match edge {
        Edge::Top => Rect { bottom: queried.top + t, ..queried },
        Edge::Bottom => Rect { top: queried.bottom - t, ..queried },
    }
}

/// Whether `ABM_SETPOS` has to be sent: nothing committed yet, or the strip changed.
pub fn needs_setpos(committed: Option<Rect>, strip: Rect) -> bool {
    committed != Some(strip)
}

/// What counts as committed after `ABM_SETPOS` for `strip` answered `answer`. Explorer always answers TRUE; 0 means the call
/// never reached it (our own tray host's forward timed out, explorer hung): nothing was reserved, so the strip is not
/// remembered as committed and the next layout sends `SETPOS` again.
pub fn committed_after(before: Option<Rect>, strip: Rect, answer: usize) -> Option<Rect> {
    if answer != 0 {
        Some(strip)
    } else {
        before
    }
}

/// Result of [`AppBar::place`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Placed {
    /// The reserved strip, and whether `SETPOS` was delivered for it (false: it was already committed, or explorer did not
    /// get the call and the next layout sends it again).
    Strip { rect: Rect, committed_now: bool },
    /// Explorer's tray window is hung; nothing was called. Try again on the next `ABN_POSCHANGED` or
    /// `TaskbarCreated`.
    ExplorerHung,
    /// Explorer refused `ABM_NEW`.
    NotRegistered,
}

/// One bar window registered with explorer as an app bar.
pub struct AppBar {
    hwnd: HWND,
    edge: Edge,
    registered: bool,
    committed: Option<Rect>,
}

fn data(hwnd: HWND, edge: Edge, rc: Rect) -> APPBARDATA {
    APPBARDATA {
        cbSize: size_of::<APPBARDATA>() as u32,
        hWnd: hwnd,
        uCallbackMessage: WM_APP_ABN,
        uEdge: match edge {
            Edge::Top => ABE_TOP,
            Edge::Bottom => ABE_BOTTOM,
        },
        rc: RECT { left: rc.left, top: rc.top, right: rc.right, bottom: rc.bottom },
        ..Default::default()
    }
}

/// `IsHungAppWindow` of explorer's primary tray window (a missing window is not hung: explorer is down and the
/// calls return at once).
pub fn explorer_hung() -> bool {
    // The window explorer owns, not the topmost of the class (ours, once the tray host runs).
    // SAFETY: `IsHungAppWindow` accepts any handle value and does not wait on the window.
    dbb_taskbar::os::windows::explorer_primary_taskbar()
        .is_some_and(|h| unsafe { IsHungAppWindow(HWND(h as *mut std::ffi::c_void)) }.as_bool())
}

impl AppBar {
    pub fn new(hwnd: HWND, edge: Edge) -> Self {
        Self { hwnd, edge, registered: false, committed: None }
    }

    pub fn is_registered(&self) -> bool {
        self.registered
    }

    /// Explorer restarted and forgot the bar: the next [`place`](Self::place) registers again.
    pub fn forget(&mut self) {
        self.registered = false;
        self.committed = None;
    }

    /// Reserves a strip of `thickness` on the `monitor` rectangle's edge: registers if needed, asks `QUERYPOS`,
    /// cuts, and sends `SETPOS` when the strip is not the committed one. The same call moves a registered bar to
    /// another monitor (S1b approach A).
    pub fn place(&mut self, monitor: Rect, thickness: i32) -> Placed {
        if explorer_hung() {
            return Placed::ExplorerHung;
        }
        if !self.registered {
            crate::guard::appbar_changing(self.hwnd.0 as isize);
            let mut d = data(self.hwnd, self.edge, monitor);
            // SAFETY: `d` is a live local with `cbSize` and `hWnd` set, as `ABM_NEW` requires.
            if unsafe { SHAppBarMessage(ABM_NEW, &mut d) } == 0 {
                return Placed::NotRegistered;
            }
            self.registered = true;
            self.committed = None;
        }
        let mut d = data(self.hwnd, self.edge, monitor);
        // SAFETY: as above; the call writes the proposed rectangle back into `d.rc`.
        unsafe { SHAppBarMessage(ABM_QUERYPOS, &mut d) };
        let queried = Rect { left: d.rc.left, top: d.rc.top, right: d.rc.right, bottom: d.rc.bottom };
        let strip = cut(self.edge, queried, thickness);
        let mut committed_now = false;
        if needs_setpos(self.committed, strip) {
            crate::guard::appbar_changing(self.hwnd.0 as isize);
            let mut d = data(self.hwnd, self.edge, strip);
            // SAFETY: as above.
            let answer = unsafe { SHAppBarMessage(ABM_SETPOS, &mut d) };
            self.committed = committed_after(self.committed, strip, answer);
            committed_now = self.committed == Some(strip);
            if !committed_now {
                log::warn!("app bar {:#x}: ABM_SETPOS was not delivered (explorer or the tray host did not answer); retried at the next layout", self.hwnd.0 as isize);
            }
        }
        Placed::Strip { rect: strip, committed_now }
    }

    /// `ABM_REMOVE`; the window is destroyed right after. A no-op when the bar is not registered.
    pub fn remove(&mut self) {
        if self.registered && !explorer_hung() {
            crate::guard::appbar_changing(self.hwnd.0 as isize);
            let mut d = data(self.hwnd, self.edge, Rect { left: 0, top: 0, right: 0, bottom: 0 });
            // SAFETY: as above.
            unsafe { SHAppBarMessage(ABM_REMOVE, &mut d) };
        }
        self.registered = false;
        self.committed = None;
    }
}

/// `ABM_REMOVE` for each window (logoff, 3.4), on a worker so a hung explorer cannot hold the UI: waits at most
/// `wait_ms`. `true` when the worker finished in time.
pub fn remove_all_bounded(hwnds: Vec<isize>, wait_ms: u64) -> bool {
    let (tx, rx) = std::sync::mpsc::channel();
    let spawned = std::thread::Builder::new().name("dbb-appbar-remove".into()).spawn(move || {
        for h in hwnds {
            let mut d = data(HWND(h as *mut _), Edge::Top, Rect { left: 0, top: 0, right: 0, bottom: 0 });
            // SAFETY: `d` is a live local with `cbSize` and `hWnd` set, as `ABM_REMOVE` requires.
            unsafe { SHAppBarMessage(ABM_REMOVE, &mut d) };
        }
        let _ = tx.send(());
    });
    spawned.is_ok() && rx.recv_timeout(std::time::Duration::from_millis(wait_ms)).is_ok()
}

/// `ABM_ACTIVATE`, for the bar's `WM_ACTIVATE`.
pub fn activate(hwnd: HWND) {
    notify(ABM_ACTIVATE, hwnd);
}

/// `ABM_WINDOWPOSCHANGED`, for the bar's `WM_WINDOWPOSCHANGED`.
pub fn window_pos_changed(hwnd: HWND) {
    notify(ABM_WINDOWPOSCHANGED, hwnd);
}

fn notify(message: u32, hwnd: HWND) {
    if explorer_hung() {
        return;
    }
    let mut d = data(hwnd, Edge::Top, Rect { left: 0, top: 0, right: 0, bottom: 0 });
    // SAFETY: `d` is a live local with `cbSize` and `hWnd` set.
    unsafe { SHAppBarMessage(message, &mut d) };
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(l: i32, t: i32, rr: i32, b: i32) -> Rect {
        Rect { left: l, top: t, right: rr, bottom: b }
    }

    #[test]
    fn s1b_rects_at_100_percent_with_the_taskbar_visible() {
        // QUERYPOS answers (0,0,2560,1392) for the monitor rectangle (the 48 px taskbar is cut off the bottom).
        let q = r(0, 0, 2560, 1392);
        assert_eq!(cut(Edge::Top, q, 37), r(0, 0, 2560, 37));
        assert_eq!(cut(Edge::Bottom, q, 85), r(0, 1307, 2560, 1392));
    }

    #[test]
    fn the_guard_hides_the_taskbar_so_the_dock_strip_starts_at_the_monitor_edge() {
        let q = r(0, 0, 2560, 1440);
        assert_eq!(cut(Edge::Bottom, q, 85), r(0, 1355, 2560, 1440));
    }

    #[test]
    fn the_secondary_monitor_keeps_its_negative_x() {
        let q = r(-2560, 0, 0, 1392);
        assert_eq!(cut(Edge::Top, q, 37), r(-2560, 0, 0, 37));
        assert_eq!(cut(Edge::Bottom, q, 85), r(-2560, 1307, 0, 1392));
    }

    #[test]
    fn a_thickness_larger_than_the_answer_is_clamped() {
        assert_eq!(cut(Edge::Top, r(0, 0, 100, 20), 50), r(0, 0, 100, 20));
        assert_eq!(cut(Edge::Bottom, r(0, 0, 100, 20), -5), r(0, 20, 100, 20));
    }

    #[test]
    fn setpos_only_when_the_strip_changed() {
        let s = r(0, 1307, 2560, 1392);
        assert!(needs_setpos(None, s));
        assert!(!needs_setpos(Some(s), s));
        assert!(needs_setpos(Some(s), r(0, 1308, 2560, 1392)));
    }

    #[test]
    fn a_setpos_that_did_not_reach_explorer_is_not_committed_and_is_sent_again() {
        let s = r(0, 0, 2560, 37);
        // Delivered: explorer answers TRUE.
        assert_eq!(committed_after(None, s, 1), Some(s));
        // Not delivered (0): still nothing committed, so the next layout needs SETPOS again.
        let after = committed_after(None, s, 0);
        assert_eq!(after, None);
        assert!(needs_setpos(after, s));
        // A failed move keeps the older strip (which is what explorer holds), and the new one is still due.
        let old = r(0, 0, 2560, 30);
        let kept = committed_after(Some(old), s, 0);
        assert_eq!(kept, Some(old));
        assert!(needs_setpos(kept, s));
    }

    #[test]
    fn moving_the_dock_to_another_monitor_changes_the_strip_and_only_the_strip() {
        // The dock moves from DISPLAY1 (0..2560) to DISPLAY2 (-2560..0): same registration, new QUERYPOS rect.
        let on_1 = cut(Edge::Bottom, r(0, 0, 2560, 1392), 85);
        let on_2 = cut(Edge::Bottom, r(-2560, 0, 0, 1392), 85);
        assert!(needs_setpos(Some(on_1), on_2));
        assert_eq!((on_2.top, on_2.bottom), (on_1.top, on_1.bottom));
        // A top bar next to it is untouched: its strip does not depend on the bottom edge.
        assert_eq!(cut(Edge::Top, r(0, 0, 2560, 1392), 37), cut(Edge::Top, r(0, 0, 2560, 1440), 37));
    }
}

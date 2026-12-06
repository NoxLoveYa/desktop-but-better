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
//! - While the tray host runs in this process, the calls do not go through `SHAppBarMessage` ([`call`]): it looks the taskbar
//!   up with `FindWindow`, which returns the host's window, and `QUERYPOS`/`SETPOS` hand the data over in shared memory made
//!   for *that* window's process. Explorer cannot open that memory (for a call from this very process it is not even a
//!   handle), answers TRUE and does nothing: no strip is reserved. The call is made to explorer's own window instead.

use std::ffi::c_void;
use std::mem::size_of;

use windows::{
    Win32::{
        Foundation::{HANDLE, HWND, LPARAM, RECT, WPARAM},
        System::DataExchange::COPYDATASTRUCT,
        UI::{
            Shell::{
                SHAllocShared, SHAppBarMessage, SHFreeShared, SHLockShared, SHUnlockShared, ABE_BOTTOM, ABE_TOP, ABM_ACTIVATE,
                ABM_GETTASKBARPOS, ABM_NEW, ABM_QUERYPOS, ABM_REMOVE, ABM_SETPOS, ABM_WINDOWPOSCHANGED, APPBARDATA,
            },
            WindowsAndMessaging::{IsHungAppWindow, SendMessageTimeoutW, SMTO_ABORTIFHUNG, WM_COPYDATA},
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

/// The app bar message as `shell32` sends it in `WM_COPYDATA` (`dwData` 0, 64 bytes, read off live calls on Windows 11
/// 26100/26300): the 40 bytes of the caller's `APPBARDATA` (32-bit `HWND`, 64-bit `lParam`), `dwMessage`, the handle of the
/// shared copy of the data (0 when the message has none) and the process that handle is valid in.
pub fn wire_message(message: u32, d: &APPBARDATA, shared: u64, process: u32) -> [u32; 16] {
    let lp = d.lParam.0 as i64 as u64;
    [
        WIRE_ABD_SIZE as u32,
        d.hWnd.0 as usize as u32,
        d.uCallbackMessage,
        d.uEdge,
        d.rc.left as u32,
        d.rc.top as u32,
        d.rc.right as u32,
        d.rc.bottom as u32,
        lp as u32,
        (lp >> 32) as u32,
        message,
        0,
        shared as u32,
        (shared >> 32) as u32,
        process,
        0,
    ]
}

/// Bytes of the `APPBARDATA` as it travels (and of the shared copy).
const WIRE_ABD_SIZE: usize = 40;

/// The messages whose data goes through shared memory (explorer answers in `rc`).
pub fn has_shared_data(message: u32) -> bool {
    matches!(message, ABM_QUERYPOS | ABM_SETPOS | ABM_GETTASKBARPOS)
}

/// How long a call waits for explorer (`SHAppBarMessage` waits without limit; `IsHungAppWindow` is checked before).
const CALL_TIMEOUT_MS: u32 = 3000;

/// `SHAppBarMessage`, or, while the tray host runs in this process, the same message sent to explorer's own window (see the
/// module docs). `0` when explorer has no window or did not answer.
pub fn call(message: u32, d: &mut APPBARDATA) -> usize {
    if !crate::tray::direct_app_bars() {
        // SAFETY: `d` is a live local with `cbSize` and `hWnd` set, as the callers make it.
        return unsafe { SHAppBarMessage(message, d) };
    }
    let Some((explorer, pid)) = crate::tray::host::find_explorer_tray(0) else { return 0 };
    let mut shared = HANDLE::default();
    if has_shared_data(message) {
        let abd = wire_message(message, d, 0, 0);
        // SAFETY: the first 40 bytes of `abd` are the data to copy; the block is made for explorer's process.
        shared = unsafe { SHAllocShared(Some(abd.as_ptr().cast()), WIRE_ABD_SIZE as u32, pid) };
        if shared.is_invalid() {
            return 0;
        }
    }
    let msg = wire_message(message, d, shared.0 as usize as u64, pid);
    let cds = COPYDATASTRUCT { dwData: 0, cbData: size_of::<[u32; 16]>() as u32, lpData: msg.as_ptr() as *mut c_void };
    let mut result = 0usize;
    // SAFETY: `cds` and `msg` outlive the synchronous call; the system copies them for explorer.
    let sent = unsafe {
        SendMessageTimeoutW(
            HWND(explorer as *mut c_void),
            WM_COPYDATA,
            WPARAM(d.hWnd.0 as usize),
            LPARAM(&cds as *const COPYDATASTRUCT as isize),
            SMTO_ABORTIFHUNG,
            CALL_TIMEOUT_MS,
            Some(&mut result),
        )
    };
    if sent.0 == 0 {
        // Explorer may still use the block: it is left alone (a leaked page in explorer beats a write into freed memory).
        return 0;
    }
    if !shared.is_invalid() {
        // SAFETY: the block is the one made above; explorer has finished with it (the call returned).
        unsafe {
            let p = SHLockShared(shared, pid);
            if !p.is_null() {
                let w = std::slice::from_raw_parts(p as *const u32, WIRE_ABD_SIZE / 4);
                d.rc = RECT { left: w[4] as i32, top: w[5] as i32, right: w[6] as i32, bottom: w[7] as i32 };
                let _ = SHUnlockShared(p);
            }
            let _ = SHFreeShared(shared, pid);
        }
    }
    result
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
            if call(ABM_NEW, &mut d) == 0 {
                return Placed::NotRegistered;
            }
            self.registered = true;
            self.committed = None;
        }
        let mut d = data(self.hwnd, self.edge, monitor);
        // The call writes the proposed rectangle back into `d.rc`.
        call(ABM_QUERYPOS, &mut d);
        let queried = Rect { left: d.rc.left, top: d.rc.top, right: d.rc.right, bottom: d.rc.bottom };
        let strip = cut(self.edge, queried, thickness);
        let mut committed_now = false;
        if needs_setpos(self.committed, strip) {
            crate::guard::appbar_changing(self.hwnd.0 as isize);
            let mut d = data(self.hwnd, self.edge, strip);
            let answer = call(ABM_SETPOS, &mut d);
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
            call(ABM_REMOVE, &mut d);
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
            call(ABM_REMOVE, &mut d);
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
    call(message, &mut d);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(l: i32, t: i32, rr: i32, b: i32) -> Rect {
        Rect { left: l, top: t, right: rr, bottom: b }
    }

    fn bar(hwnd: usize, edge: u32, rc: (i32, i32, i32, i32)) -> APPBARDATA {
        APPBARDATA {
            cbSize: size_of::<APPBARDATA>() as u32,
            hWnd: HWND(hwnd as *mut c_void),
            uCallbackMessage: 0x8001,
            uEdge: edge,
            rc: RECT { left: rc.0, top: rc.1, right: rc.2, bottom: rc.3 },
            ..Default::default()
        }
    }

    #[test]
    fn the_wire_message_has_the_words_shell32_sent_for_the_top_bar_of_the_second_monitor() {
        // The layout of a live capture (2026-12-06, Windows 11 26300): `ABM_NEW` (no shared data) and `ABM_SETPOS` (a handle,
        // here 0xc18a) of the top bar at (-2560, 0, 0, 28), the handle valid in process 0x8ef8.
        let d = bar(0x1f50360, ABE_TOP, (-2560, 0, 0, 28));
        assert_eq!(
            wire_message(ABM_NEW, &d, 0, 0x8ef8),
            [0x28, 0x1f50360, 0x8001, 1, 0xfffff600, 0, 0, 28, 0, 0, 0, 0, 0, 0, 0x8ef8, 0]
        );
        assert_eq!(
            wire_message(ABM_SETPOS, &d, 0xc18a, 0x8ef8),
            [0x28, 0x1f50360, 0x8001, 1, 0xfffff600, 0, 0, 28, 0, 0, 3, 0, 0xc18a, 0, 0x8ef8, 0]
        );
    }

    #[test]
    fn a_wide_handle_and_a_negative_lparam_keep_both_halves() {
        let mut d = bar(0x10, ABE_BOTTOM, (0, 0, 0, 0));
        d.lParam = LPARAM(-1);
        let w = wire_message(ABM_QUERYPOS, &d, 0x25c_e939_ab50, 1);
        assert_eq!((w[8], w[9]), (u32::MAX, u32::MAX));
        assert_eq!((w[12], w[13]), (0xe939_ab50, 0x25c));
        assert_eq!(w[10], ABM_QUERYPOS);
    }

    #[test]
    fn only_the_messages_that_answer_in_rc_carry_shared_data() {
        assert!(has_shared_data(ABM_QUERYPOS) && has_shared_data(ABM_SETPOS) && has_shared_data(ABM_GETTASKBARPOS));
        for m in [ABM_NEW, ABM_REMOVE, ABM_ACTIVATE, ABM_WINDOWPOSCHANGED] {
            assert!(!has_shared_data(m), "{m}");
        }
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

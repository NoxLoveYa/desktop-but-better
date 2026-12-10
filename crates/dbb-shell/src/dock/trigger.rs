//! The reveal trigger of an auto-hiding dock (docs/shell-design.md 4): a topmost window along the bottom edge of the
//! dock's monitor, `dock.reveal_zone_px` tall across the dock's span ([`autohide::zone`](super::autohide::zone)). Layered
//! with a window alpha of 1 (practically invisible, yet it takes the mouse: only per-pixel alpha 0 is click-through) and
//! never activated. Its shape is the zone's: a settled dock takes its glass rows out of it with a window region.
//!
//! The procedure never touches the app state (see `msgs`): the first `WM_MOUSEMOVE` of an entry arms
//! `TrackMouseEvent(TME_LEAVE)` and posts [`wm::TRIGGER`] (`wParam` = the window, `lParam` = [`Event::Enter`]); the
//! `WM_MOUSELEAVE` posts it again with [`Event::Leave`]. Two messages per visit of the cursor, none while it is elsewhere.
//! While the dock is up ([`Trigger::set_moves`]) the later moves of a visit post [`Event::Move`], coalesced to one in
//! flight per window ([`Trigger::take_move`]): the cursor in the strip under the glass magnifies the dock and leaving the
//! strip sideways ends the hover, neither of which the enter and the leave say. A button press or release on the window
//! posts [`wm::TRIGGER_BUTTON`]: the band is over the dock's lower rows and its margins while the dock rises or is shown,
//! so the app hands the click to the dock when it landed on it.
//!
//! Only the layout and the check of a hidden dock's trigger put the window on top of the topmost windows
//! ([`Trigger::place`], [`Trigger::raise`]); a change of the dock's phase reshapes it where it stands ([`Trigger::reshape`]).
//!
//! A trigger with another monitor below it ([`Trigger::set_dwell`]) is a pass-through edge: the entry also arms
//! `TME_HOVER` and posts the 1 only at `WM_MOUSEHOVER`, after [`DWELL_MS`](super::autohide::DWELL_MS) at rest.
//!
//! The user data of the window: bit 0 = a leave is tracked, bit 1 = the dwell mode, bit 2 = moves are posted, bit 3 = a
//! move is in flight.

use windows::{
    core::{w, PCWSTR},
    Win32::{
        Foundation::{
            GetLastError, ERROR_CLASS_ALREADY_EXISTS, HWND, LPARAM, LRESULT, POINT, WPARAM,
        },
        Graphics::Gdi::{CombineRgn, CreateRectRgn, DeleteObject, SetWindowRgn, RGN_DIFF},
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Input::KeyboardAndMouse::{
                TrackMouseEvent, TME_CANCEL, TME_HOVER, TME_LEAVE, TRACKMOUSEEVENT,
            },
            WindowsAndMessaging::{
                CreateWindowExW, DefWindowProcW, DestroyWindow, GetWindowLongPtrW, LoadCursorW,
                RegisterClassExW, SetLayeredWindowAttributes, SetWindowLongPtrW, SetWindowPos,
                ShowWindow, WindowFromPoint, GWLP_USERDATA, HWND_TOPMOST, IDC_ARROW, LWA_ALPHA,
                SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SW_HIDE, SW_SHOWNOACTIVATE,
                WM_ERASEBKGND, WM_MOUSEACTIVATE, WM_MOUSEMOVE, WNDCLASSEXW, WS_EX_LAYERED,
                WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
            },
        },
    },
};

use dbb_win::ole::{self, DropReg, SharedZones};

use super::autohide::Zone;
use super::drop;
use super::input::{
    WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDOWN, WM_MBUTTONUP, WM_RBUTTONDOWN, WM_RBUTTONUP,
};
use super::wm;
use crate::bar::Rect;
use crate::glass_window::with_keys;

const CLASS: PCWSTR = w!("DesktopButBetter.DockTrigger");
/// `WM_MOUSELEAVE` (in `Win32::UI::Controls`, which the crate does not enable).
const WM_MOUSELEAVE: u32 = 0x02A3;
/// `WM_MOUSEHOVER` (same module).
const WM_MOUSEHOVER: u32 = 0x02A1;
/// User data bit: a leave is tracked.
const TRACKING: isize = 1;
/// User data bit: the reveal waits for a dwell.
const DWELL: isize = 2;
/// User data bit: the moves of a visit are posted ([`Trigger::set_moves`]).
const MOVES: isize = 4;
/// User data bit: a move is posted and not taken yet ([`Trigger::take_move`]).
const MOVE_PENDING: isize = 8;

/// What the trigger tells the app: the `lParam` of [`wm::TRIGGER`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    /// The cursor left the window.
    Leave = 0,
    /// The cursor entered the window (after the dwell, on a pass-through edge).
    Enter = 1,
    /// The cursor moved on the window, the dock being up.
    Move = 2,
}

impl Event {
    /// The event a posted `lParam` stands for.
    pub fn from_lparam(lparam: isize) -> Self {
        match lparam {
            1 => Self::Enter,
            2 => Self::Move,
            _ => Self::Leave,
        }
    }
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_MOUSEMOVE => {
            // SAFETY: plain calls on our own window; bit 0 of the user data is set while a leave is being tracked.
            unsafe {
                let flags = GetWindowLongPtrW(hwnd, GWLP_USERDATA);
                if flags & TRACKING == 0 {
                    SetWindowLongPtrW(hwnd, GWLP_USERDATA, flags | TRACKING);
                    let dwell = flags & DWELL != 0;
                    let mut e = TRACKMOUSEEVENT {
                        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: if dwell {
                            TME_LEAVE | TME_HOVER
                        } else {
                            TME_LEAVE
                        },
                        hwndTrack: hwnd,
                        dwHoverTime: if dwell { super::autohide::DWELL_MS } else { 0 },
                    };
                    let _ = TrackMouseEvent(&mut e);
                    if !dwell {
                        post(hwnd, Event::Enter);
                    }
                } else {
                    let next = after_move(flags, || post(hwnd, Event::Move));
                    if next != flags {
                        SetWindowLongPtrW(hwnd, GWLP_USERDATA, next);
                    }
                }
            }
            LRESULT(0)
        }
        WM_MOUSEHOVER => {
            post(hwnd, Event::Enter);
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            // SAFETY: as above.
            unsafe {
                SetWindowLongPtrW(
                    hwnd,
                    GWLP_USERDATA,
                    GetWindowLongPtrW(hwnd, GWLP_USERDATA) & !TRACKING,
                )
            };
            post(hwnd, Event::Leave);
            LRESULT(0)
        }
        // The band takes the click; the app decides whether it landed on the dock (rising under it) and hands it on.
        WM_LBUTTONDOWN | WM_LBUTTONUP | WM_RBUTTONDOWN | WM_RBUTTONUP | WM_MBUTTONDOWN
        | WM_MBUTTONUP => {
            let window = u64::from(hwnd.0 as usize as u32);
            crate::msgs::post(
                wm::TRIGGER_BUTTON,
                ((window << 32) | u64::from(msg)) as usize,
                with_keys(lp.0, wp.0),
            );
            LRESULT(0)
        }
        WM_MOUSEACTIVATE => LRESULT(3), // MA_NOACTIVATE
        WM_ERASEBKGND => LRESULT(1),
        // SAFETY: forwarding the message this procedure was called with.
        _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}

/// `false` when the message was not posted.
fn post(hwnd: HWND, event: Event) -> bool {
    crate::msgs::post(wm::TRIGGER, hwnd.0 as usize, event as isize)
}

/// The user data after a move of a visit that is already entered: the move is posted (`post` says whether it was) only with
/// [`MOVES`] set and no move in flight, and then [`MOVE_PENDING`] is set; a post that failed leaves the flags as they were,
/// so the next move tries again.
fn after_move(flags: isize, post: impl FnOnce() -> bool) -> isize {
    if flags & (MOVES | MOVE_PENDING) == MOVES && post() {
        flags | MOVE_PENDING
    } else {
        flags
    }
}

/// The user data once the posted move was received.
fn after_take(flags: isize) -> isize {
    flags & !MOVE_PENDING
}

#[cfg(test)]
mod tests;

/// The trigger window of one dock. Hidden until [`Trigger::place`].
pub struct Trigger {
    hwnd: HWND,
    at: Option<Zone>,
    /// What the window's drop target answers: `Reveal` over the window (`drop::trigger_zones`), kept with `at`.
    zones: SharedZones,
    /// The window's drop target, while OLE is up (`Trigger::set_drop`).
    drop: Option<DropReg>,
}

impl Trigger {
    pub fn new() -> Result<Self, String> {
        // SAFETY: plain calls with literals; the procedure is `extern "system"`; the window is destroyed in `Drop`.
        unsafe {
            let instance = GetModuleHandleW(None).map_err(|e| format!("GetModuleHandleW: {e}"))?;
            let wc = WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(proc),
                hInstance: instance.into(),
                hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
                lpszClassName: CLASS,
                ..Default::default()
            };
            if RegisterClassExW(&wc) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
                return Err("RegisterClassExW(dock trigger) failed".into());
            }
            let hwnd = CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST,
                CLASS,
                w!("desktop-but-better dock trigger"),
                WS_POPUP,
                0,
                0,
                1,
                1,
                None,
                None,
                Some(instance.into()),
                None,
            )
            .map_err(|e| format!("CreateWindowExW(dock trigger): {e}"))?;
            if let Err(e) = SetLayeredWindowAttributes(hwnd, Default::default(), 1, LWA_ALPHA) {
                let _ = DestroyWindow(hwnd);
                return Err(format!("SetLayeredWindowAttributes(dock trigger): {e}"));
            }
            Ok(Self {
                hwnd,
                at: None,
                zones: SharedZones::default(),
                drop: None,
            })
        }
    }

    /// Makes the window a drop target (`Some`: `notify` posts what the drag does) or ends it (`None`). Only a change is
    /// applied. A drag over the window brings the dock up; nothing can be dropped here (`drop::trigger_zones`).
    pub fn set_drop(&mut self, notify: Option<ole::Notify>) {
        match (notify, self.drop.is_some()) {
            (Some(notify), false) => {
                match ole::register_drop(self.hwnd, self.zones.clone(), notify) {
                    Ok(reg) => self.drop = Some(reg),
                    Err(e) => log::debug!("dock trigger drop target: {e}"),
                }
            }
            (None, true) => self.drop = None,
            _ => {}
        }
    }

    /// The zones follow the window: its band while it is shown, nothing while it is hidden.
    fn write_zones(&self) {
        let zones = drop::trigger_zones(self.at.map(|z| z.bounds));
        if *self.zones.borrow() != zones {
            *self.zones.borrow_mut() = zones;
        }
    }

    pub fn hwnd(&self) -> isize {
        self.hwnd.0 as isize
    }

    /// The window's rectangle (screen pixels), `None` while it is hidden.
    pub fn bounds(&self) -> Option<Rect> {
        self.at.map(|z| z.bounds)
    }

    /// Shows the window as `zone` says (screen pixels), put on top of the topmost windows, without activating it. Only a
    /// change is applied. The layout calls it; a change of phase calls [`Trigger::reshape`].
    pub fn place(&mut self, zone: Zone) {
        self.put(zone, true);
    }

    /// [`Trigger::place`] for a change of shape (the dock's phase): the window keeps its place in the z-order, so the slide
    /// of every reveal does not lift it over the topmost windows of other apps again (the touch keyboard, which sits on
    /// the same edge). A window that is not shown yet is put on top.
    pub fn reshape(&mut self, zone: Zone) {
        self.put(zone, self.at.is_none());
    }

    fn put(&mut self, zone: Zone, raise: bool) {
        if self.at == Some(zone) {
            return;
        }
        let rect = zone.bounds;
        let (after, flags) = if raise {
            (Some(HWND_TOPMOST), SWP_NOACTIVATE)
        } else {
            (None, SWP_NOACTIVATE | SWP_NOZORDER)
        };
        // SAFETY: plain calls on our own window.
        unsafe {
            let _ = SetWindowPos(
                self.hwnd,
                after,
                rect.left,
                rect.top,
                rect.width().max(1),
                rect.height().max(1),
                flags,
            );
            self.shape(&zone);
            if self.at.is_none() {
                let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
            }
        }
        self.at = Some(zone);
        self.write_zones();
    }

    /// The window region: the whole window, or the window without the zone's hole. The system owns a region once it is
    /// set; one it refuses is deleted here.
    ///
    /// # Safety
    /// Plain GDI and window calls on our own window; the regions are made and handed on or deleted here.
    unsafe fn shape(&self, zone: &Zone) {
        let (b, Some(hole)) = (zone.bounds, zone.cutout) else {
            // SAFETY: the caller's.
            unsafe { SetWindowRgn(self.hwnd, None, false) };
            return;
        };
        // SAFETY: the caller's; both regions belong to this call (the hole is deleted, the rest handed on).
        unsafe {
            let whole = CreateRectRgn(0, 0, b.width(), b.height());
            let gone = CreateRectRgn(
                hole.left - b.left,
                hole.top - b.top,
                hole.right - b.left,
                hole.bottom - b.top,
            );
            let made = CombineRgn(Some(whole), Some(whole), Some(gone), RGN_DIFF).0 != 0;
            let _ = DeleteObject(gone.into());
            if !made || SetWindowRgn(self.hwnd, Some(whole), false) == 0 {
                let _ = DeleteObject(whole.into());
            }
        }
    }

    /// Puts the window on top of the topmost windows again (a window that went topmost after it covers it), without
    /// moving or activating it. Nothing when it is hidden.
    pub fn raise(&self) {
        if self.at.is_some() {
            // SAFETY: a plain call on our own window.
            let _ = unsafe {
                SetWindowPos(
                    self.hwnd,
                    Some(HWND_TOPMOST),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                )
            };
        }
    }

    /// The window the cursor would find on the bottom row, in the middle of the trigger, when it is not the trigger
    /// (something topmost lies over it); `None` when the trigger is what is there, or it is hidden. A hole in the zone
    /// is never on that row of a hidden dock's whole band.
    pub fn covered_by(&self) -> Option<isize> {
        let at = self.at?.bounds;
        let point = POINT {
            x: (at.left + at.right) / 2,
            y: at.bottom - 1,
        };
        // SAFETY: a plain call; it does not send messages to other threads' windows.
        let under = unsafe { WindowFromPoint(point) }.0 as isize;
        super::autohide::notes::trigger_covered(under, self.hwnd.0 as isize).then_some(under)
    }

    /// The reveal waits for a dwell ([`DWELL_MS`](super::autohide::DWELL_MS)) instead of the first move: another monitor
    /// lies under the trigger.
    pub fn set_dwell(&self, dwell: bool) {
        // SAFETY: plain calls on our own window.
        unsafe {
            let flags = GetWindowLongPtrW(self.hwnd, GWLP_USERDATA);
            SetWindowLongPtrW(
                self.hwnd,
                GWLP_USERDATA,
                if dwell { flags | DWELL } else { flags & !DWELL },
            );
        }
    }

    /// The moves of the cursor on the window are posted ([`Event::Move`]) while `on`: the dock is up, so the strip under its
    /// glass is part of it. Off, a hidden or hiding dock hears the entry and the leave only (zero cost while the cursor is
    /// elsewhere or the dock is down).
    pub fn set_moves(&self, on: bool) {
        // SAFETY: plain calls on our own window.
        unsafe {
            let flags = GetWindowLongPtrW(self.hwnd, GWLP_USERDATA);
            SetWindowLongPtrW(
                self.hwnd,
                GWLP_USERDATA,
                if on { flags | MOVES } else { flags & !MOVES },
            );
        }
    }

    /// The posted [`Event::Move`] was received: the next move posts again.
    pub fn take_move(&self) {
        // SAFETY: plain calls on our own window.
        unsafe {
            let flags = GetWindowLongPtrW(self.hwnd, GWLP_USERDATA);
            SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, after_take(flags));
        }
    }

    /// Hides the window (a fullscreen app runs on the monitor). A leave that was tracked will not come (the window is
    /// hidden): the tracking and the flag are reset, so the next entry arms again.
    pub fn hide(&mut self) {
        if self.at.take().is_some() {
            // SAFETY: plain calls on our own window.
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_HIDE);
                let mut e = TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_CANCEL | TME_LEAVE | TME_HOVER,
                    hwndTrack: self.hwnd,
                    dwHoverTime: 0,
                };
                let _ = TrackMouseEvent(&mut e);
                SetWindowLongPtrW(
                    self.hwnd,
                    GWLP_USERDATA,
                    GetWindowLongPtrW(self.hwnd, GWLP_USERDATA) & !(TRACKING | MOVE_PENDING),
                );
            }
            self.write_zones();
        }
    }
}

impl Drop for Trigger {
    fn drop(&mut self) {
        // The drop target goes before its window.
        self.drop = None;
        // SAFETY: our window, destroyed once.
        let _ = unsafe { DestroyWindow(self.hwnd) };
    }
}

//! The reveal trigger of an auto-hiding dock (docs/shell-design.md 4): a topmost window along the bottom edge of the
//! dock's monitor, `dock.reveal_zone_px` tall across the dock's span ([`autohide::zone`](super::autohide::zone)). Layered
//! with a window alpha of 1 (practically invisible, yet it takes the mouse: only per-pixel alpha 0 is click-through) and
//! never activated. Its shape is the zone's: a settled dock takes its glass rows out of it with a window region.
//!
//! The procedure never touches the app state (see `msgs`): the first `WM_MOUSEMOVE` of an entry arms
//! `TrackMouseEvent(TME_LEAVE)` and posts [`wm::TRIGGER`] (`wParam` = the window, `lParam` = 1); the `WM_MOUSELEAVE`
//! posts it again with 0. Two messages per visit of the cursor, none while it is elsewhere. A button press or release
//! on the window posts [`wm::TRIGGER_BUTTON`]: the band is over the dock's lower rows and its margins while the dock
//! rises or is shown, so the app hands the click to the dock when it landed on it.
//!
//! Only the layout and the check of a hidden dock's trigger put the window on top of the topmost windows
//! ([`Trigger::place`], [`Trigger::raise`]); a change of the dock's phase reshapes it where it stands ([`Trigger::reshape`]).
//!
//! A trigger with another monitor below it ([`Trigger::set_dwell`]) is a pass-through edge: the entry also arms
//! `TME_HOVER` and posts the 1 only at `WM_MOUSEHOVER`, after [`DWELL_MS`](super::autohide::DWELL_MS) at rest.
//!
//! The user data of the window: bit 0 = a leave is tracked, bit 1 = the dwell mode.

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

use super::autohide::Zone;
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
                        post(hwnd, 1);
                    }
                }
            }
            LRESULT(0)
        }
        WM_MOUSEHOVER => {
            post(hwnd, 1);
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
            post(hwnd, 0);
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

fn post(hwnd: HWND, over: isize) {
    crate::msgs::post(wm::TRIGGER, hwnd.0 as usize, over);
}

/// The trigger window of one dock. Hidden until [`Trigger::place`].
pub struct Trigger {
    hwnd: HWND,
    at: Option<Zone>,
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
            Ok(Self { hwnd, at: None })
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
                    GetWindowLongPtrW(self.hwnd, GWLP_USERDATA) & !TRACKING,
                );
            }
        }
    }
}

impl Drop for Trigger {
    fn drop(&mut self) {
        // SAFETY: our window, destroyed once.
        let _ = unsafe { DestroyWindow(self.hwnd) };
    }
}

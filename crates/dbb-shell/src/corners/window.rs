//! The corner window (`docs/dock-extras.md` 6.3): one invisible 1 × 1 pixel topmost window on a true corner, the way
//! `dock::trigger` is one along the dock's edge. Layered with a window alpha of 1 (practically invisible, yet it takes the
//! mouse), never activated.
//!
//! The procedure never touches the app state (see `msgs`): the first `WM_MOUSEMOVE` of a visit arms `TrackMouseEvent` and
//! posts [`WM_APP_CORNER`] (`wParam` = the window, `lParam` = [`Posted::pack`]); `WM_MOUSEHOVER` posts the dwell,
//! `WM_MOUSELEAVE` the leave, a button message posts the press and cancels the hover for the rest of the visit. Three
//! messages per visit, none while the cursor is elsewhere. With a delay of 0 the entry arms only the leave and posts the
//! enter and the dwell at once (`TME_HOVER` with 0 would mean the system's default hover time).
//!
//! The user data of the window: bit 0 = a leave is tracked; from bit 8 the dwell delay in milliseconds.

use windows::{
    core::{w, PCWSTR},
    Win32::{
        Foundation::{
            GetLastError, ERROR_CLASS_ALREADY_EXISTS, HWND, LPARAM, LRESULT, POINT, WPARAM,
        },
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Input::KeyboardAndMouse::{
                TrackMouseEvent, TME_CANCEL, TME_HOVER, TME_LEAVE, TRACKMOUSEEVENT,
                TRACKMOUSEEVENT_FLAGS,
            },
            WindowsAndMessaging::{
                CreateWindowExW, DefWindowProcW, DestroyWindow, GetWindowLongPtrW, LoadCursorW,
                RegisterClassExW, SetLayeredWindowAttributes, SetWindowLongPtrW, SetWindowPos,
                ShowWindow, WindowFromPoint, GWLP_USERDATA, HWND_TOPMOST, IDC_ARROW, LWA_ALPHA,
                SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SW_HIDE, WM_ERASEBKGND,
                WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDOWN, WM_MBUTTONUP, WM_MOUSEACTIVATE,
                WM_MOUSEMOVE, WM_RBUTTONDOWN, WM_RBUTTONUP, WM_XBUTTONDOWN, WM_XBUTTONUP,
                WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
                WS_POPUP,
            },
        },
    },
};

use super::machine::{Kind, Posted};
use crate::msgs::dock_extras::WM_APP_CORNER;

const CLASS: PCWSTR = w!("DesktopButBetter.Corner");
/// `WM_MOUSELEAVE` (in `Win32::UI::Controls`, which the crate does not enable).
const WM_MOUSELEAVE: u32 = 0x02A3;
/// `WM_MOUSEHOVER` (same module).
const WM_MOUSEHOVER: u32 = 0x02A1;
/// User data bit: a leave is tracked, so the visit has begun.
const TRACKING: isize = 1;
/// The delay lives above this many low bits of the user data.
const DELAY_SHIFT: u32 = 8;

/// What the first move of a visit must do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Entry {
    /// The visit has begun already.
    Tracked,
    /// Track the leave and a hover of this many milliseconds.
    Hover(u32),
    /// A delay of 0: track the leave, post the enter and the dwell now.
    Immediate,
}

fn entry(flags: isize) -> Entry {
    if flags & TRACKING != 0 {
        return Entry::Tracked;
    }
    match delay_of(flags) {
        0 => Entry::Immediate,
        ms => Entry::Hover(ms),
    }
}

fn delay_of(flags: isize) -> u32 {
    (flags >> DELAY_SHIFT) as u32
}

fn with_delay(flags: isize, ms: u32) -> isize {
    (flags & ((1 << DELAY_SHIFT) - 1)) | ((ms as isize) << DELAY_SHIFT)
}

/// Posts what happened to the app window; `false` when the post failed.
fn post(hwnd: HWND, kind: Kind, keys: usize, msg: u32) -> bool {
    let posted = Posted {
        kind,
        keys: keys as u16,
        msg,
    };
    crate::msgs::post(WM_APP_CORNER, hwnd.0 as usize, posted.pack())
}

fn track(hwnd: HWND, flags: TRACKMOUSEEVENT_FLAGS, hover_ms: u32) {
    let mut e = TRACKMOUSEEVENT {
        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
        dwFlags: flags,
        hwndTrack: hwnd,
        dwHoverTime: hover_ms,
    };
    // SAFETY: a plain call with a filled structure on our own window.
    let _ = unsafe { TrackMouseEvent(&mut e) };
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_MOUSEMOVE => {
            // SAFETY: plain calls on our own window; bit 0 of the user data is set while a leave is being tracked.
            let flags = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) };
            let step = entry(flags);
            if step != Entry::Tracked {
                // SAFETY: as above.
                unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, flags | TRACKING) };
            }
            match step {
                Entry::Tracked => {}
                Entry::Hover(ms) => {
                    track(hwnd, TME_LEAVE | TME_HOVER, ms);
                    post(hwnd, Kind::Enter, wp.0, 0);
                }
                Entry::Immediate => {
                    track(hwnd, TME_LEAVE, 0);
                    post(hwnd, Kind::Enter, wp.0, 0);
                    post(hwnd, Kind::Dwell, wp.0, 0);
                }
            }
            LRESULT(0)
        }
        WM_MOUSEHOVER => {
            post(hwnd, Kind::Dwell, wp.0, 0);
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
            post(hwnd, Kind::Leave, 0, 0);
            LRESULT(0)
        }
        // The press ends the visit's chance to fire; the app hands it on to a bar of ours when one has input there.
        WM_LBUTTONDOWN | WM_LBUTTONUP | WM_RBUTTONDOWN | WM_RBUTTONUP | WM_MBUTTONDOWN
        | WM_MBUTTONUP | WM_XBUTTONDOWN | WM_XBUTTONUP => {
            track(hwnd, TME_CANCEL | TME_HOVER, 0);
            post(hwnd, Kind::Button, wp.0, msg);
            LRESULT(0)
        }
        WM_MOUSEACTIVATE => LRESULT(3), // MA_NOACTIVATE
        WM_ERASEBKGND => LRESULT(1),
        // SAFETY: forwarding the message this procedure was called with.
        _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}

#[cfg(test)]
mod tests;

/// The window of one corner. Created hidden; [`CornerWindow::show`] puts it on its pixel.
pub struct CornerWindow {
    hwnd: HWND,
    point: POINT,
}

impl CornerWindow {
    /// A hidden window for the corner pixel `point`, dwelling `delay_ms` before it posts the dwell.
    pub fn new(point: POINT, delay_ms: u32) -> Result<Self, String> {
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
                return Err("RegisterClassExW(corner) failed".into());
            }
            let hwnd = CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST,
                CLASS,
                w!("desktop-but-better corner"),
                WS_POPUP,
                point.x,
                point.y,
                1,
                1,
                None,
                None,
                Some(instance.into()),
                None,
            )
            .map_err(|e| format!("CreateWindowExW(corner): {e}"))?;
            if let Err(e) = SetLayeredWindowAttributes(hwnd, Default::default(), 1, LWA_ALPHA) {
                let _ = DestroyWindow(hwnd);
                return Err(format!("SetLayeredWindowAttributes(corner): {e}"));
            }
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, with_delay(0, delay_ms));
            Ok(Self { hwnd, point })
        }
    }

    pub fn hwnd(&self) -> isize {
        self.hwnd.0 as isize
    }

    /// The dwell the next visit waits for (a visit under way keeps the one it armed).
    pub fn set_delay(&self, delay_ms: u32) {
        // SAFETY: plain calls on our own window.
        unsafe {
            let flags = GetWindowLongPtrW(self.hwnd, GWLP_USERDATA);
            SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, with_delay(flags, delay_ms));
        }
    }

    /// Shows the window on its pixel, on top of the topmost windows, without activating it.
    pub fn show(&self) {
        // SAFETY: a plain call on our own window.
        let _ = unsafe {
            SetWindowPos(
                self.hwnd,
                Some(HWND_TOPMOST),
                self.point.x,
                self.point.y,
                1,
                1,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            )
        };
    }

    /// Hides the window (a fullscreen app runs on the monitor). A leave that was tracked will not come, so the tracking
    /// and its flag are reset: the next visit arms again.
    pub fn hide(&self) {
        // SAFETY: plain calls on our own window.
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_HIDE);
            track(self.hwnd, TME_CANCEL | TME_LEAVE | TME_HOVER, 0);
            SetWindowLongPtrW(
                self.hwnd,
                GWLP_USERDATA,
                GetWindowLongPtrW(self.hwnd, GWLP_USERDATA) & !TRACKING,
            );
        }
    }

    /// Puts the window on top of the topmost windows again, without moving or activating it.
    pub fn raise(&self) {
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

    /// Another window is on the corner pixel (a topmost window that came after this one). One `WindowFromPoint`, which
    /// sends no messages.
    pub fn is_covered(&self) -> bool {
        // SAFETY: a plain call.
        let under = unsafe { WindowFromPoint(self.point) };
        under != self.hwnd
    }
}

impl Drop for CornerWindow {
    fn drop(&mut self) {
        // SAFETY: our window, destroyed once.
        let _ = unsafe { DestroyWindow(self.hwnd) };
    }
}

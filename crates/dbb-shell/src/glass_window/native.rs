//! The two Win32 windows of a glass window (docs/shell-design.md 4.1): the visible window that carries both
//! composition trees and is click-through (`WS_EX_LAYERED | WS_EX_TRANSPARENT`), and an invisible input window of the
//! same rectangle whose window region is the glass shape (`dbb_win::hit_test`). Both are topmost tool windows that never
//! activate.

use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};

use dbb_win::backdrop::windows_set::class_name;
use dbb_win::comp::REQUIRED_EX_STYLE;
use windows::{
    core::{w, PCWSTR},
    Win32::{
        Foundation::{
            GetLastError, ERROR_CLASS_ALREADY_EXISTS, HWND, LPARAM, LRESULT, POINT, WPARAM,
        },
        Graphics::{
            Dwm::{
                DwmSetWindowAttribute, DWMWA_BORDER_COLOR, DWMWA_COLOR_NONE,
                DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND, DWM_WINDOW_CORNER_PREFERENCE,
            },
            Gdi::{CreateRectRgn, DeleteObject, ScreenToClient, SetWindowRgn},
        },
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            HiDpi::GetDpiForWindow,
            Input::KeyboardAndMouse::{TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT},
            WindowsAndMessaging::{
                CreateWindowExW, DefWindowProcW, DestroyWindow, LoadCursorW, PostMessageW,
                RegisterClassExW, SetLayeredWindowAttributes, SetWindowPos, ShowWindow,
                WindowFromPoint, HWND_BOTTOM, HWND_TOPMOST, IDC_ARROW, LWA_ALPHA, SWP_NOACTIVATE,
                SWP_NOMOVE, SWP_NOSIZE, SW_SHOWNOACTIVATE, WM_CAPTURECHANGED, WM_ERASEBKGND,
                WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDOWN, WM_MBUTTONUP, WM_MOUSEACTIVATE,
                WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_RBUTTONDOWN, WM_RBUTTONUP, WNDCLASSEXW,
                WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
                WS_EX_TRANSPARENT, WS_POPUP,
            },
        },
    },
};

use dbb_win::backdrop::Rect;

// --- mouse input of the input windows ------------------------------------------------------------------------------
//
// The input window is the only one that gets the mouse (the visible window is click-through). Its procedure never
// touches the app state (see `msgs`): it posts the message the app registered with [`set_input_message`] to the app
// window. `wParam` = input window handle (32 significant bits) << 32 | the mouse message; `lParam` = the message's own
// (client position). Moves are coalesced: at most one is in flight and it carries the latest position
// ([`take_move`]), so a 1000 Hz mouse does not flood the queue.

/// `WM_MOUSELEAVE` (in `Win32::UI::Controls`, which the crate does not enable).
const WM_MOUSELEAVE: u32 = 0x02A3;

/// The app's message for forwarded mouse input; 0 = not set, nothing is forwarded.
static INPUT_MSG: AtomicU32 = AtomicU32::new(0);
/// The latest `WM_MOUSEMOVE` as `window << 32 | lParam` (both 32 bits).
static LAST_MOVE: AtomicU64 = AtomicU64::new(0);
static MOVE_PENDING: AtomicBool = AtomicBool::new(false);

thread_local! {
    /// Input windows with `TrackMouseEvent(TME_LEAVE)` armed (it fires once and must be asked again).
    static TRACKED: RefCell<Vec<isize>> = const { RefCell::new(Vec::new()) };
}

/// Forwards the mouse messages of every input window to the app window as `msg`.
pub fn set_input_message(msg: u32) {
    INPUT_MSG.store(msg, Ordering::Release);
}

/// The packed `wParam` of a forwarded message: (input window, mouse message).
pub fn unpack_input(wparam: usize) -> (u32, u32) {
    ((wparam >> 32) as u32, wparam as u32)
}

/// The `lParam` of a forwarded button message: the position in the low 32 bits as Windows sent it, the message's key flags
/// (`wParam`: `MK_SHIFT`, `MK_CONTROL`, the buttons) from bit 32. A reader that takes the two position words ignores them.
pub fn with_keys(lparam: isize, wparam: usize) -> isize {
    (u64::from(lparam as u32) | ((wparam as u64 & 0xFFFF) << 32)) as isize
}

/// The latest coalesced move: (input window, `lParam`). Clears the pending flag first, so a move that arrives while
/// the caller works posts the next message.
pub fn take_move() -> Option<(u32, isize)> {
    MOVE_PENDING.store(false, Ordering::Release);
    let packed = LAST_MOVE.load(Ordering::Acquire);
    (packed != 0).then_some(((packed >> 32) as u32, packed as u32 as i32 as isize))
}

/// A key flag no mouse message carries (`MK_*` stop at `0x40`): set on a press that a popup passed on to a bar
/// ([`press_to_bar`]). It travels in the forwarded `lParam` ([`with_keys`]) and lets the app tell that press from the
/// user's own ([`through_change`]).
const MK_THROUGH: usize = 0x8000;

/// What a forwarded mouse message does to "the press of this click was passed on by a popup": `Some(true)` for a press
/// that was, `Some(false)` for any other press (the click it belonged to is over), `None` for every other message.
pub fn through_change(msg: u32, lparam: isize) -> Option<bool> {
    matches!(msg, WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN)
        .then(|| ((lparam as u64) >> 32) & MK_THROUGH as u64 != 0)
}

/// Is `msg` the release of a button?
pub fn is_release(msg: u32) -> bool {
    matches!(msg, WM_LBUTTONUP | WM_RBUTTONUP | WM_MBUTTONUP)
}

/// Is `class` the class of a bar's input window?
fn is_bar_input(class: &str) -> bool {
    class == "DesktopButBetter.Input"
}

/// The press `msg` (a button-down message, `mk` the button's `MK_*` flag) at the screen point `(x, y)`, posted to the input
/// window of a top bar or a dock there, as if the user had pressed it with nothing holding the mouse. `false`: nothing of
/// the bars is there, or the post was refused. The release that follows reaches the bar by itself, so the two make one
/// click.
pub fn press_to_bar(x: i32, y: i32, msg: u32, mk: usize) -> bool {
    let at = POINT { x, y };
    // SAFETY: plain calls with values and a live local; a window that is gone fails them.
    unsafe {
        let hwnd = WindowFromPoint(at);
        if hwnd.0.is_null() || !is_bar_input(&class_name(hwnd.0 as isize)) {
            return false;
        }
        let mut client = at;
        if !ScreenToClient(hwnd, &mut client).as_bool() {
            return false;
        }
        let lparam = (u32::from(client.y as u16) << 16) | u32::from(client.x as u16);
        PostMessageW(
            Some(hwnd),
            msg,
            WPARAM(mk | MK_THROUGH),
            LPARAM(lparam as isize),
        )
        .is_ok()
    }
}

fn post_input(wparam: usize, lparam: isize) {
    let msg = INPUT_MSG.load(Ordering::Acquire);
    if msg != 0 {
        crate::msgs::post(msg, wparam, lparam);
    }
}

/// Tracks the leave of `hwnd` (once: nothing when it is tracked already). Windows posts `WM_MOUSELEAVE` at once when the
/// cursor is not on the window.
pub(crate) fn arm_leave(hwnd: HWND) {
    let key = hwnd.0 as isize;
    let fresh = TRACKED.with(|t| {
        let mut t = t.borrow_mut();
        if t.contains(&key) {
            false
        } else {
            t.push(key);
            true
        }
    });
    if fresh {
        let mut e = TRACKMOUSEEVENT {
            cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
            dwFlags: TME_LEAVE,
            hwndTrack: hwnd,
            dwHoverTime: 0,
        };
        // SAFETY: `e` is a live local of the size passed in `cbSize`.
        let _ = unsafe { TrackMouseEvent(&mut e) };
    }
}

/// The procedure of the input windows: [`default_proc`] plus the forwarding of mouse moves, buttons and leave.
pub unsafe extern "system" fn input_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    crate::trace::count("input", msg);
    let window = u64::from(hwnd.0 as usize as u32);
    match msg {
        WM_MOUSEMOVE => {
            arm_leave(hwnd);
            LAST_MOVE.store((window << 32) | u64::from(lp.0 as u32), Ordering::Release);
            if !MOVE_PENDING.swap(true, Ordering::AcqRel) {
                post_input(WM_MOUSEMOVE as usize, 0);
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN | WM_LBUTTONUP | WM_RBUTTONDOWN | WM_RBUTTONUP | WM_MBUTTONDOWN
        | WM_MBUTTONUP => {
            post_input(
                ((window << 32) | u64::from(msg)) as usize,
                with_keys(lp.0, wp.0),
            );
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            TRACKED.with(|t| t.borrow_mut().retain(|h| *h != hwnd.0 as isize));
            post_input(((window << 32) | u64::from(msg)) as usize, 0);
            LRESULT(0)
        }
        // The capture of a drag went elsewhere (or was released by us: the receiver then has nothing pressed). `lParam` is
        // a window handle, not a position: the receiver gets 0.
        WM_CAPTURECHANGED => {
            post_input(((window << 32) | u64::from(msg)) as usize, 0);
            LRESULT(0)
        }
        // The wheel: the delta (the high word of `wParam`, signed) goes in `lParam`; the receiver knows the pointer's
        // item from the moves. The system delivers it to the window under the pointer (the "scroll inactive windows"
        // setting, on by default), also to a window that never has the focus.
        WM_MOUSEWHEEL => {
            let delta = (wp.0 >> 16) as u16 as i16;
            post_input(
                ((window << 32) | u64::from(msg)) as usize,
                isize::from(delta),
            );
            LRESULT(0)
        }
        // SAFETY: forwarding the message this procedure was called with.
        _ => unsafe { default_proc(hwnd, msg, wp, lp) },
    }
}

/// A window procedure.
pub type WndProc = unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT;

/// The class and window procedure of the visible window. The procedure must not touch the app state (see `msgs`); it
/// should answer `WM_MOUSEACTIVATE` with `MA_NOACTIVATE` and `WM_ERASEBKGND` with 1, as [`default_proc`] does.
#[derive(Clone, Copy)]
pub struct Spec {
    pub class: PCWSTR,
    pub proc: WndProc,
}

const CLASS_INPUT: PCWSTR = w!("DesktopButBetter.Input");

/// The procedure of a window that does nothing special: never activates, paints nothing.
pub unsafe extern "system" fn default_proc(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
) -> LRESULT {
    crate::trace::count("barwnd", msg);
    match msg {
        WM_MOUSEACTIVATE => LRESULT(3), // MA_NOACTIVATE
        WM_ERASEBKGND => LRESULT(1),
        // SAFETY: forwarding the message this procedure was called with.
        _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}

/// Registers `class` (once per process; asking again is not an error).
pub(super) fn register(class: PCWSTR, proc: WndProc) {
    // SAFETY: plain calls; the class name is a literal and the procedure is `extern "system"`.
    unsafe {
        let instance = GetModuleHandleW(None).unwrap_or_default();
        let cursor = LoadCursorW(None, IDC_ARROW).unwrap_or_default();
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(proc),
            hInstance: instance.into(),
            hCursor: cursor,
            lpszClassName: class,
            ..Default::default()
        };
        if RegisterClassExW(&wc) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
            log::error!("RegisterClassExW failed for a glass window class");
        }
    }
}

/// No DWM border and no DWM corner rounding. On Windows 11 DWM rounds the corners of every top-level window and draws
/// its 1 px border (the accent colour on an active window) along them; on these full-rectangle windows that left one
/// stray coloured pixel at each outer corner of the bar. All glass shapes are drawn by us, so DWM has nothing to add.
/// Older Windows ignores both attributes.
fn no_dwm_frame(hwnd: HWND) {
    let (round, border) = (DWMWCP_DONOTROUND, DWMWA_COLOR_NONE);
    // SAFETY: our window; each value outlives its call and the size passed is its size.
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            (&round as *const DWM_WINDOW_CORNER_PREFERENCE).cast(),
            size_of::<DWM_WINDOW_CORNER_PREFERENCE>() as u32,
        );
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_BORDER_COLOR,
            (&border as *const u32).cast(),
            size_of::<u32>() as u32,
        );
    }
}

pub(super) fn create(
    class: PCWSTR,
    ex: windows::Win32::UI::WindowsAndMessaging::WINDOW_EX_STYLE,
    rect: Rect,
) -> Result<HWND, String> {
    // SAFETY: plain calls with literals and values; the window is destroyed by `Pair::destroy`.
    let hwnd = unsafe {
        let instance = GetModuleHandleW(None).map_err(|e| format!("GetModuleHandleW: {e}"))?;
        CreateWindowExW(
            ex,
            class,
            w!("desktop-but-better"),
            WS_POPUP,
            rect.left,
            rect.top,
            rect.width().max(1),
            rect.height().max(1),
            None,
            None,
            Some(instance.into()),
            None,
        )
        .map_err(|e| format!("CreateWindowExW: {e}"))?
    };
    no_dwm_frame(hwnd);
    Ok(hwnd)
}

/// The visible window and its input window, both hidden.
pub struct Pair {
    pub visible: HWND,
    pub input: HWND,
}

impl Pair {
    pub fn create(spec: &Spec, rect: Rect) -> Result<Self, String> {
        register(spec.class, spec.proc);
        register(CLASS_INPUT, input_proc);
        let ex = REQUIRED_EX_STYLE | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST;
        let visible = create(spec.class, ex | WS_EX_LAYERED | WS_EX_TRANSPARENT, rect)?;
        // SAFETY: our window; the layered window needs its alpha set before it is shown.
        if let Err(e) =
            unsafe { SetLayeredWindowAttributes(visible, Default::default(), 255, LWA_ALPHA) }
        {
            // SAFETY: the window was made above and is destroyed once.
            let _ = unsafe { DestroyWindow(visible) };
            return Err(format!("SetLayeredWindowAttributes: {e}"));
        }
        let input = match create(CLASS_INPUT, ex, rect) {
            Ok(h) => h,
            Err(e) => {
                // SAFETY: as above.
                let _ = unsafe { DestroyWindow(visible) };
                return Err(e);
            }
        };
        Ok(Self { visible, input })
    }

    /// Shows both windows without activating them.
    pub fn show(&self) {
        // SAFETY: our windows; `SW_SHOWNOACTIVATE` never takes the foreground.
        unsafe {
            let _ = ShowWindow(self.visible, SW_SHOWNOACTIVATE);
            let _ = ShowWindow(self.input, SW_SHOWNOACTIVATE);
        }
    }

    /// Topmost, or at the bottom of the z-order (a fullscreen app runs on the monitor). Never activates.
    pub fn set_topmost(&self, topmost: bool) {
        let after = if topmost { HWND_TOPMOST } else { HWND_BOTTOM };
        for h in [self.visible, self.input] {
            // SAFETY: our windows; no move, no size, no activation.
            let _ = unsafe {
                SetWindowPos(
                    h,
                    Some(after),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                )
            };
        }
    }

    /// Clips the visible window to `clip` (window pixels), or lifts the clip. The system owns the region once set.
    pub fn set_clip(&self, clip: Option<Rect>) {
        // SAFETY: our window; the region is made here and either handed to the system or deleted.
        unsafe {
            match clip {
                Some(c) => {
                    let region =
                        CreateRectRgn(c.left, c.top, c.right.max(c.left), c.bottom.max(c.top));
                    if SetWindowRgn(self.visible, Some(region), false) == 0 {
                        let _ = DeleteObject(region.into());
                    }
                }
                None => {
                    SetWindowRgn(self.visible, None, false);
                }
            }
        }
    }

    /// Destroys both windows. Call once, after everything that targets them is gone.
    pub fn destroy(&self) {
        // The input window may still be tracked for its mouse leave: that never arrives now.
        TRACKED.with(|t| t.borrow_mut().retain(|h| *h != self.input.0 as isize));
        // SAFETY: our windows, destroyed once.
        unsafe {
            let _ = DestroyWindow(self.input);
            let _ = DestroyWindow(self.visible);
        }
    }

    /// The scale of the monitor the visible window is on (96 = 100 %), 96 when Windows does not say.
    pub fn dpi(&self) -> u32 {
        // SAFETY: a plain call on our window.
        match unsafe { GetDpiForWindow(self.visible) } {
            0 => 96,
            d => d,
        }
    }
}

#[cfg(test)]
mod tests;

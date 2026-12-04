//! The two Win32 windows of a glass window (docs/shell-design.md 4.1): the visible window that carries both
//! composition trees and is click-through (`WS_EX_LAYERED | WS_EX_TRANSPARENT`), and an invisible input window of the
//! same rectangle whose window region is the glass shape (`dbb_win::hit_test`). Both are topmost tool windows that never
//! activate.

use dbb_win::{comp::REQUIRED_EX_STYLE, window::raw_window_rect};
use windows::{
    core::{w, PCWSTR},
    Win32::{
        Foundation::{GetLastError, ERROR_CLASS_ALREADY_EXISTS, HWND, LPARAM, LRESULT, WPARAM},
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            HiDpi::GetDpiForWindow,
            WindowsAndMessaging::{
                CreateWindowExW, DefWindowProcW, DestroyWindow, LoadCursorW, RegisterClassExW, SetLayeredWindowAttributes,
                SetWindowPos, ShowWindow, HWND_BOTTOM, HWND_TOPMOST, IDC_ARROW, LWA_ALPHA, SWP_NOACTIVATE, SWP_NOMOVE,
                SWP_NOSIZE, SW_SHOWNOACTIVATE, WM_ERASEBKGND, WM_MOUSEACTIVATE, WNDCLASSEXW, WS_EX_LAYERED,
                WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
            },
        },
    },
};

use dbb_win::backdrop::Rect;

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
pub unsafe extern "system" fn default_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => LRESULT(3), // MA_NOACTIVATE
        WM_ERASEBKGND => LRESULT(1),
        // SAFETY: forwarding the message this procedure was called with.
        _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}

/// Registers `class` (once per process; asking again is not an error).
fn register(class: PCWSTR, proc: WndProc) {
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

fn create(class: PCWSTR, ex: windows::Win32::UI::WindowsAndMessaging::WINDOW_EX_STYLE, rect: Rect) -> Result<HWND, String> {
    // SAFETY: plain calls with literals and values; the window is destroyed by `Pair::destroy`.
    unsafe {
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
        .map_err(|e| format!("CreateWindowExW: {e}"))
    }
}

/// The visible window and its input window, both hidden.
pub struct Pair {
    pub visible: HWND,
    pub input: HWND,
}

impl Pair {
    pub fn create(spec: &Spec, rect: Rect) -> Result<Self, String> {
        register(spec.class, spec.proc);
        register(CLASS_INPUT, default_proc);
        let ex = REQUIRED_EX_STYLE | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST;
        let visible = create(spec.class, ex | WS_EX_LAYERED | WS_EX_TRANSPARENT, rect)?;
        // SAFETY: our window; the layered window needs its alpha set before it is shown.
        if let Err(e) = unsafe { SetLayeredWindowAttributes(visible, Default::default(), 255, LWA_ALPHA) } {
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
            let _ = unsafe { SetWindowPos(h, Some(after), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE) };
        }
    }

    /// Destroys both windows. Call once, after everything that targets them is gone.
    pub fn destroy(&self) {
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

    /// Where the visible window is now, `(left, top, right, bottom)`.
    pub fn rect(&self) -> Option<(i32, i32, i32, i32)> {
        raw_window_rect(self.visible)
    }
}

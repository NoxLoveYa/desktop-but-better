//! The thumbnail layer: a window of ours that DWM fills with the thumbnails registered into it.
//!
//! Made like the backdrop's mirror window (`backdrop::mirror_window`): a popup with no redirection bitmap (the
//! thumbnails are its only content), layered at full opacity, click-through (`HTTRANSPARENT` from the procedure plus
//! `WS_EX_TRANSPARENT`), never activated, no taskbar button, topmost. It is a window of its own because DWM draws a
//! thumbnail over its destination's content and the stacking with a composition tree is not documented.

use windows::{
    core::PCWSTR,
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, WPARAM},
        System::LibraryLoader::GetModuleHandleW,
        UI::WindowsAndMessaging::{
            CreateWindowExW, DefWindowProcW, DestroyWindow, LoadCursorW, RegisterClassExW,
            SetLayeredWindowAttributes, SetWindowPos, ShowWindow, HWND_TOPMOST, IDC_ARROW,
            LWA_ALPHA, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOOWNERZORDER, SWP_NOSIZE, SW_HIDE,
            SW_SHOWNOACTIVATE, WM_ERASEBKGND, WM_MOUSEACTIVATE, WM_NCHITTEST, WNDCLASSEXW,
            WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW,
            WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
        },
    },
};

use super::{win32, Rect, Result};

/// `HTTRANSPARENT`: the hit test passes to the window below.
const HTTRANSPARENT: isize = -1;
/// `MA_NOACTIVATE`: a click does not activate the window.
const MA_NOACTIVATE: isize = 3;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_NCHITTEST => LRESULT(HTTRANSPARENT),
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE),
        WM_ERASEBKGND => LRESULT(1),
        // SAFETY: forwarding the message this procedure was called with.
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

/// The destination window of a set of thumbnails. Created hidden; destroyed when dropped (which also ends every
/// thumbnail registered into it: drop the [`Thumbnail`](super::Thumbnail)s first, they unregister cleanly).
#[derive(Debug)]
pub struct ThumbLayer {
    hwnd: HWND,
    /// The screen rectangle the window covers now.
    rect: Rect,
}

impl ThumbLayer {
    /// Makes the window over `screen` (virtual-desktop pixels), hidden. Call on the thread that will own it (the UI
    /// thread): the window's messages are pumped there.
    pub fn new(screen: Rect) -> Result<Self> {
        // SAFETY: a plain call; null asks for this process's module.
        let instance = unsafe { GetModuleHandleW(None) }.map_err(win32("GetModuleHandleW"))?;
        let class_name = wide("dbb-thumb-layer");
        let class = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(window_proc),
            hInstance: instance.into(),
            // SAFETY: a plain call loading a system cursor.
            hCursor: unsafe { LoadCursorW(None, IDC_ARROW) }.unwrap_or_default(),
            lpszClassName: PCWSTR(class_name.as_ptr()),
            ..Default::default()
        };
        // SAFETY: `class` points at live strings. Registering twice fails with "class exists": harmless.
        unsafe { RegisterClassExW(&class) };
        let ex = WS_EX_TOPMOST
            | WS_EX_TOOLWINDOW
            | WS_EX_NOACTIVATE
            | WS_EX_LAYERED
            | WS_EX_TRANSPARENT
            | WS_EX_NOREDIRECTIONBITMAP;
        let title = wide("dbb thumbnail layer");
        // SAFETY: the class and title strings are live for the call.
        let hwnd = unsafe {
            CreateWindowExW(
                ex,
                PCWSTR(class_name.as_ptr()),
                PCWSTR(title.as_ptr()),
                WS_POPUP,
                screen.left,
                screen.top,
                screen.width().max(1),
                screen.height().max(1),
                None,
                None,
                Some(instance.into()),
                None,
            )
        }
        .map_err(win32("CreateWindowExW (thumbnail layer)"))?;
        let layer = Self { hwnd, rect: screen };
        // SAFETY: a plain call on the window just made; if it fails the drop destroys the window.
        unsafe { SetLayeredWindowAttributes(hwnd, Default::default(), 255, LWA_ALPHA) }
            .map_err(win32("SetLayeredWindowAttributes"))?;
        Ok(layer)
    }

    /// The window, as an integer: the `dest` of [`Thumbnail::register`](super::Thumbnail::register).
    pub fn hwnd(&self) -> isize {
        self.hwnd.0 as isize
    }

    /// The screen rectangle the window covers.
    pub fn rect(&self) -> Rect {
        self.rect
    }

    /// Shows the window without activating it.
    pub fn show(&self) {
        // SAFETY: a plain call on a window of this value; the result is the previous visibility.
        let _ = unsafe { ShowWindow(self.hwnd, SW_SHOWNOACTIVATE) };
    }

    /// Hides the window (thumbnails stay registered and draw again when it is shown).
    pub fn hide(&self) {
        // SAFETY: as `show`.
        let _ = unsafe { ShowWindow(self.hwnd, SW_HIDE) };
    }

    /// Moves and sizes the window to `screen` without activating it, and puts it at the top of the topmost band.
    /// Does nothing when it is there already.
    pub fn set_rect(&mut self, screen: Rect) {
        if screen == self.rect {
            return;
        }
        // SAFETY: a plain call on a window of this value.
        let _ = unsafe {
            SetWindowPos(
                self.hwnd,
                Some(HWND_TOPMOST),
                screen.left,
                screen.top,
                screen.width().max(1),
                screen.height().max(1),
                SWP_NOACTIVATE | SWP_NOOWNERZORDER,
            )
        };
        self.rect = screen;
    }

    /// Raises the window to the top of the topmost band without activating it: after the popup's own windows were
    /// shown or activated (a popup activated above the layer would hide the thumbnails).
    pub fn raise(&self) {
        // SAFETY: a plain call on a window of this value.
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

impl Drop for ThumbLayer {
    fn drop(&mut self) {
        // SAFETY: the window was made by `new` on the thread that drops it, and is destroyed once.
        let _ = unsafe { DestroyWindow(self.hwnd) };
    }
}

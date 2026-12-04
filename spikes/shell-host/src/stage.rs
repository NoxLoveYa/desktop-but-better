//! The stage: an opaque window behind the bar, left half dark grey, right half light grey, so the
//! backdrop under the bar is one sharp vertical edge. Moved by `SetWindowPos`, never by the mouse,
//! never activated. Lives on the thread that made it; call [`Stage::pump`] there.

use windows::{
    core::PCWSTR,
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM},
        Graphics::Gdi::{BeginPaint, CreateSolidBrush, EndPaint, FillRect, PAINTSTRUCT},
        System::LibraryLoader::GetModuleHandleW,
        UI::WindowsAndMessaging::{
            CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClientRect,
            PeekMessageW, RegisterClassExW, SetWindowPos, ShowWindow, TranslateMessage, MSG,
            PM_REMOVE, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER, SW_SHOWNOACTIVATE, WM_ERASEBKGND,
            WM_MOUSEACTIVATE, WM_PAINT, WNDCLASSEXW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
            WS_EX_TOPMOST, WS_POPUP,
        },
    },
};

/// Grey level left of the split.
pub const DARK: u8 = 40;
/// Grey level right of the split.
pub const LIGHT: u8 = 215;

unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => LRESULT(3),
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            // SAFETY: the standard paint sequence on this window's own message.
            unsafe {
                let dc = BeginPaint(hwnd, &mut ps);
                let mut r = RECT::default();
                let _ = GetClientRect(hwnd, &mut r);
                let mid = (r.right - r.left) / 2;
                let dark = CreateSolidBrush(rgb(DARK));
                let light = CreateSolidBrush(rgb(LIGHT));
                FillRect(dc, &RECT { right: mid, ..r }, dark);
                FillRect(dc, &RECT { left: mid, ..r }, light);
                let _ = windows::Win32::Graphics::Gdi::DeleteObject(dark.into());
                let _ = windows::Win32::Graphics::Gdi::DeleteObject(light.into());
                let _ = EndPaint(hwnd, &ps);
            }
            LRESULT(0)
        }
        // SAFETY: forwarding the message this procedure was called with.
        _ => unsafe { DefWindowProcW(hwnd, msg, w, l) },
    }
}

fn rgb(v: u8) -> windows::Win32::Foundation::COLORREF {
    windows::Win32::Foundation::COLORREF(v as u32 | (v as u32) << 8 | (v as u32) << 16)
}

pub struct Stage {
    pub hwnd: HWND,
}

impl Stage {
    pub fn new(x: i32, y: i32, w: i32, h: i32) -> Result<Self, String> {
        let class_name: Vec<u16> = "shell-host-stage\0".encode_utf16().collect();
        // SAFETY: plain calls; the strings live for the calls.
        unsafe {
            let instance = GetModuleHandleW(None).map_err(|e| e.to_string())?;
            let class = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(window_proc),
                hInstance: instance.into(),
                lpszClassName: PCWSTR(class_name.as_ptr()),
                ..Default::default()
            };
            RegisterClassExW(&class);
            let hwnd = CreateWindowExW(
                // Topmost, so no window of the owner's can cover it; the bar is raised above it.
                WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
                PCWSTR(class_name.as_ptr()),
                PCWSTR(class_name.as_ptr()),
                WS_POPUP,
                x,
                y,
                w,
                h,
                None,
                None,
                Some(instance.into()),
                None,
            )
            .map_err(|e| format!("stage CreateWindowExW: {e}"))?;
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            Ok(Self { hwnd })
        }
    }

    /// Moves the top-left corner to `(x, y)`.
    pub fn move_to(&self, x: i32, y: i32) {
        // SAFETY: a plain call on the stage's own window.
        let _ = unsafe {
            SetWindowPos(self.hwnd, None, x, y, 0, 0, SWP_NOACTIVATE | SWP_NOSIZE | SWP_NOZORDER)
        };
    }

    /// Handles the thread's pending messages.
    pub fn pump(&self) {
        let mut msg = MSG::default();
        // SAFETY: the standard message loop step on the owning thread.
        unsafe {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }
}

impl Drop for Stage {
    fn drop(&mut self) {
        // SAFETY: destroying the window this value made, on its own thread.
        let _ = unsafe { DestroyWindow(self.hwnd) };
    }
}

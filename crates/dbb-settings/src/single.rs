//! One settings window at a time. The first process holds a named mutex; a later one posts a message to the first
//! window (found by its class) and exits. `--page <name>` rides in the message, so "Dock settings…" lands on the Dock
//! page of the window that is already open.

use dbb_settings::page::Page;
use windows::{
    core::PCWSTR,
    Win32::{
        Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, LPARAM, WPARAM},
        System::Threading::CreateMutexW,
        UI::WindowsAndMessaging::{
            FindWindowW, IsIconic, PostMessageW, SetForegroundWindow, ShowWindow, SW_RESTORE,
            WM_APP,
        },
    },
};

use crate::gfx::CLASS_NAME;

/// Posted to the first window: `wParam` is the page index plus one, or 0 for "just come to the front".
pub const WM_SHOW_PAGE: u32 = WM_APP + 0x51;

/// True for the first instance. The mutex lives until the process ends. When the mutex cannot be made the answer is also
/// true: two windows are better than none.
pub fn claim() -> bool {
    // SAFETY: plain calls; the handle is either closed here or kept (leaked) for the life of the process.
    unsafe {
        match CreateMutexW(
            None,
            false,
            windows::core::w!("Local\\desktop-but-better.settings"),
        ) {
            Ok(handle) => {
                if GetLastError() == ERROR_ALREADY_EXISTS {
                    let _ = CloseHandle(handle);
                    false
                } else {
                    true
                }
            }
            Err(e) => {
                log::warn!("single-instance mutex: {e}");
                true
            }
        }
    }
}

/// Brings the first instance's window to the front and, with `page`, on that page. False when no such window exists
/// (the first instance is still starting up).
pub fn activate_first(page: Option<Page>) -> bool {
    let class: Vec<u16> = CLASS_NAME
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    // SAFETY: `class` is NUL-terminated and outlives the call; the window belongs to another process and every call
    // below tolerates a window that has gone away.
    unsafe {
        let Ok(hwnd) = FindWindowW(PCWSTR(class.as_ptr()), PCWSTR::null()) else {
            return false;
        };
        let word = page.map_or(0, |p| p.index() + 1);
        let _ = PostMessageW(Some(hwnd), WM_SHOW_PAGE, WPARAM(word), LPARAM(0));
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
        let _ = SetForegroundWindow(hwnd);
        true
    }
}

//! One settings window at a time. The first process holds a named mutex; a later one posts a message to the first
//! window (found by its class) and exits. `--page <name>` rides in the message, so "Dock settings…" lands on the Dock
//! page of the window that is already open.

use crate::{page::Page, Flavor};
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

/// Posted to the first window: `wParam` is the page index plus one, or 0 for "just come to the front".
pub const WM_SHOW_PAGE: u32 = WM_APP + 0x51;

/// True for the first instance. The mutex lives until the process ends. When the mutex cannot be made the answer is also
/// true: two windows are better than none.
pub fn claim(flavor: Flavor) -> bool {
    let name = wide(flavor.mutex());
    // SAFETY: plain calls; `name` is NUL-terminated and outlives the call; the handle is either closed here or kept
    // (leaked) for the life of the process.
    unsafe {
        match CreateMutexW(None, false, PCWSTR(name.as_ptr())) {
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

/// How long a second launch waits for the first window to appear (the first instance holds the mutex while it builds its
/// window, which takes well under a second) and how often it looks.
const FIRST_WINDOW_WAIT: std::time::Duration = std::time::Duration::from_secs(3);
const FIRST_WINDOW_STEP: std::time::Duration = std::time::Duration::from_millis(100);

/// [`activate_first`], waiting a little for a first instance that is still opening its window, so the page of a second
/// launch (`--page dock`) is not lost. This short-lived process has nothing else to do. Logs when it gave up.
pub fn activate_first_waiting(flavor: Flavor, page: Option<Page>) -> bool {
    let started = std::time::Instant::now();
    loop {
        if activate_first(flavor, page) {
            return true;
        }
        if started.elapsed() >= FIRST_WINDOW_WAIT {
            log::warn!("the open settings window never appeared; {page:?} was not shown");
            return false;
        }
        std::thread::sleep(FIRST_WINDOW_STEP);
    }
}

/// Brings the first instance's window to the front and, with `page`, on that page. False when no such window exists
/// (the first instance is still starting up).
pub fn activate_first(flavor: Flavor, page: Option<Page>) -> bool {
    let class = wide(flavor.class_name());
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

/// `s` as a NUL-terminated UTF-16 string.
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

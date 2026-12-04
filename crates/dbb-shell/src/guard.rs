//! The UI's side of the guard link (docs/shell-design.md 3.3): plain registered window messages posted to the
//! guard's hidden window, and the guard's process handle in the wait set (the guard died: the watchdog restores the
//! taskbar, the UI leaves). The names and the restart exit code come from `dbb_taskbar::supervise`, so the two sides
//! cannot drift.

use dbb_taskbar::supervise::{MSG_APPBAR_ADD, MSG_APPBAR_DEL, MSG_QUIT_ALL};
use windows::{
    core::PCWSTR,
    Win32::{
        Foundation::{CloseHandle, HANDLE, HWND, LPARAM, WPARAM},
        System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE},
        UI::WindowsAndMessaging::{GetWindowThreadProcessId, PostMessageW, RegisterWindowMessageW},
    },
};

pub use dbb_taskbar::supervise::EXIT_RESTART;

fn register(name: &str) -> u32 {
    let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
    // SAFETY: `wide` is NUL-terminated and outlives the call.
    let id = unsafe { RegisterWindowMessageW(PCWSTR(wide.as_ptr())) };
    if id == 0 {
        log::warn!("RegisterWindowMessageW({name}) failed: the guard cannot be told");
    }
    id
}

/// The guard's mailbox. All posts are fire and forget; a guard that is gone makes them fail harmlessly.
pub struct GuardLink {
    hwnd: HWND,
    add: u32,
    del: u32,
    quit_all: u32,
    process: Option<HANDLE>,
}

impl GuardLink {
    /// `guard_hwnd` is the value of `--guard <hwnd>`.
    pub fn connect(guard_hwnd: isize) -> Self {
        let hwnd = HWND(guard_hwnd as *mut _);
        let mut pid = 0u32;
        // SAFETY: `pid` is a live local; a dead window gives 0.
        unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
        let process = if pid == 0 {
            log::warn!("guard window {guard_hwnd:#x} is gone");
            None
        } else {
            // SAFETY: a plain call; the handle is closed in `Drop`.
            match unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, pid) } {
                Ok(h) => Some(h),
                Err(e) => {
                    log::warn!("OpenProcess(guard {pid}): {e}; a dying guard will not stop the UI");
                    None
                }
            }
        };
        Self { hwnd, add: register(MSG_APPBAR_ADD), del: register(MSG_APPBAR_DEL), quit_all: register(MSG_QUIT_ALL), process }
    }

    /// The guard's process handle, signalled when it exits; for the wait set.
    pub fn process(&self) -> Option<HANDLE> {
        self.process
    }

    fn post(&self, msg: u32, w: usize) {
        if msg == 0 {
            return;
        }
        // SAFETY: a plain call with values only.
        if let Err(e) = unsafe { PostMessageW(Some(self.hwnd), msg, WPARAM(w), LPARAM(0)) } {
            log::debug!("guard post {msg:#x}: {e}");
        }
    }

    /// `DBB_APPBAR_ADD`: a bar window that was registered with `ABM_NEW`.
    pub fn bar_added(&self, bar: isize) {
        self.post(self.add, bar as usize);
    }

    /// `DBB_APPBAR_DEL`: the bar is going away.
    pub fn bar_removed(&self, bar: isize) {
        self.post(self.del, bar as usize);
    }

    /// `DBB_QUIT_ALL`: the menu's "Quit". The guard restores the taskbar and waits for the UI to leave.
    pub fn quit_all(&self) {
        self.post(self.quit_all, 0);
    }
}

impl Drop for GuardLink {
    fn drop(&mut self) {
        if let Some(h) = self.process.take() {
            // SAFETY: opened by `OpenProcess` above and not used again.
            let _ = unsafe { CloseHandle(h) };
        }
    }
}

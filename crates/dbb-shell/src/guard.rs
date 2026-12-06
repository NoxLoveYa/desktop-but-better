//! The UI's side of the guard link (docs/shell-design.md 3.3): plain registered window messages posted to the
//! guard's hidden window, and the guard's process handle in the wait set (the guard died: the watchdog restores the
//! taskbar, the UI leaves). The names and the restart exit code come from `dbb_taskbar::supervise`, so the two sides
//! cannot drift.

use dbb_taskbar::supervise::{
    pack_point, MSG_APPBAR_ADD, MSG_APPBAR_CHANGED, MSG_APPBAR_DEL, MSG_QUIT_ALL,
    MSG_REVEAL_TASKBAR, MSG_TRAY_HOSTING, MSG_UI_READY, REVEAL_ON_POINT,
};
use std::sync::OnceLock;
use windows::{
    core::PCWSTR,
    Win32::{
        Foundation::{CloseHandle, HANDLE, HWND, LPARAM, WPARAM},
        System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE},
        UI::WindowsAndMessaging::{
            AllowSetForegroundWindow, GetWindowThreadProcessId, PostMessageW,
            RegisterWindowMessageW,
        },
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

/// The guard window and the id of `DBB_APPBAR_CHANGED`, for [`appbar_changing`] (called from `appbar.rs`, which has no
/// `GuardLink`). Set once by [`GuardLink::connect`].
static CHANGED: OnceLock<(isize, u32)> = OnceLock::new();

/// `DBB_APPBAR_CHANGED`: the UI is about to register, move or remove the app bar `bar` (`ABM_NEW`, `ABM_SETPOS`,
/// `ABM_REMOVE`). Explorer re-lays out and re-shows its taskbar meanwhile; the guard must not count that as a fight with
/// explorer. Posted before the call, so it is in the guard's queue ahead of the show events. A no-op without a guard.
pub fn appbar_changing(bar: isize) {
    let Some(&(hwnd, msg)) = CHANGED.get() else {
        return;
    };
    if msg == 0 {
        return;
    }
    // SAFETY: a plain call with values only; a dead guard window makes it fail harmlessly.
    let _ = unsafe {
        PostMessageW(
            Some(HWND(hwnd as *mut _)),
            msg,
            WPARAM(bar as usize),
            LPARAM(0),
        )
    };
}

/// The guard window and the id of `DBB_TRAY_HOSTING`, for [`tray_hosting_from_host`]: the tray host's thread tells the guard
/// by itself, as soon as its window exists (the UI's message may be late or lost, and a UI that dies in between would leave
/// apps with icons in a window nobody serves). Set once by [`GuardLink::connect`].
static TRAY_HOSTING: OnceLock<(isize, u32)> = OnceLock::new();

/// `DBB_TRAY_HOSTING` from the host's thread (idempotent with the UI's own post of the same value). A no-op without a guard.
pub fn tray_hosting_from_host(on: bool) {
    let Some(&(hwnd, msg)) = TRAY_HOSTING.get() else {
        return;
    };
    if msg == 0 {
        return;
    }
    // SAFETY: a plain call with values only; a dead guard window makes it fail harmlessly.
    if let Err(e) = unsafe {
        PostMessageW(
            Some(HWND(hwnd as *mut _)),
            msg,
            WPARAM(usize::from(on)),
            LPARAM(0),
        )
    } {
        log::debug!("guard post DBB_TRAY_HOSTING {on}: {e}");
    }
}

/// The guard's mailbox. All posts are fire and forget; a guard that is gone makes them fail harmlessly.
pub struct GuardLink {
    hwnd: HWND,
    add: u32,
    del: u32,
    quit_all: u32,
    reveal: u32,
    ready: u32,
    tray_hosting: u32,
    /// The guard's process id (0 when its window is gone), for `AllowSetForegroundWindow`.
    pid: u32,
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
        let _ = CHANGED.set((guard_hwnd, register(MSG_APPBAR_CHANGED)));
        let tray_hosting = register(MSG_TRAY_HOSTING);
        let _ = TRAY_HOSTING.set((guard_hwnd, tray_hosting));
        Self {
            hwnd,
            add: register(MSG_APPBAR_ADD),
            del: register(MSG_APPBAR_DEL),
            quit_all: register(MSG_QUIT_ALL),
            reveal: register(MSG_REVEAL_TASKBAR),
            ready: register(MSG_UI_READY),
            tray_hosting,
            pid,
            process,
        }
    }

    /// The guard's process handle, signalled when it exits; for the wait set.
    pub fn process(&self) -> Option<HANDLE> {
        self.process
    }

    fn post(&self, msg: u32, w: usize, l: isize) {
        if msg == 0 {
            return;
        }
        // SAFETY: a plain call with values only.
        if let Err(e) = unsafe { PostMessageW(Some(self.hwnd), msg, WPARAM(w), LPARAM(l)) } {
            log::debug!("guard post {msg:#x}: {e}");
        }
    }

    /// `DBB_APPBAR_ADD`: a bar window that was registered with `ABM_NEW`.
    pub fn bar_added(&self, bar: isize) {
        self.post(self.add, bar as usize, 0);
    }

    /// `DBB_APPBAR_DEL`: the bar is going away.
    pub fn bar_removed(&self, bar: isize) {
        self.post(self.del, bar as usize, 0);
    }

    /// `DBB_UI_READY`: a bar of this process is visible (or there is none to show). Until the guard hears it, it keeps
    /// the Windows taskbar shown (docs/shell-design.md 3.7). `window` is any window of this process (the guard checks
    /// its process id).
    pub fn ui_ready(&self, window: isize) {
        self.post(self.ready, window as usize, 0);
    }

    /// The guard's process id (0 when its window was gone at connect).
    pub fn pid(&self) -> u32 {
        self.pid
    }

    /// `DBB_TRAY_HOSTING`: this process owns (`true`) or no longer owns (`false`) a `Shell_TrayWnd`. A UI that dies while
    /// it does cannot tell the apps to go back to explorer: the guard then does (docs/shell-design.md 6.5).
    pub fn tray_hosting(&self, on: bool) {
        self.post(self.tray_hosting, usize::from(on), 0);
    }

    /// `DBB_QUIT_ALL`: the menu's "Quit". The guard restores the taskbar and waits for the UI to leave.
    pub fn quit_all(&self) {
        self.post(self.quit_all, 0, 0);
    }

    /// `DBB_REVEAL_TASKBAR`: the dbb menu's "Show Windows taskbar" (docs/shell-design.md 3.6). The guard shows the
    /// taskbar and hides it again when the foreground leaves it. `point`: a point on the monitor whose taskbar gets
    /// the focus (`None`: the primary one).
    ///
    /// The menu click just made this process the foreground one, so it may hand the foreground over: without that,
    /// `SetForegroundWindow` in the guard fails while an elevated app (which the guard may not take the foreground
    /// from) is in front.
    pub fn reveal_taskbar(&self, point: Option<(i32, i32)>) {
        if self.pid != 0 {
            // SAFETY: a plain call with a process id; a failure (no right to hand over) only leaves the guard's own
            // fallbacks to work.
            if let Err(e) = unsafe { AllowSetForegroundWindow(self.pid) } {
                log::debug!("AllowSetForegroundWindow(guard {}): {e}", self.pid);
            }
        }
        let (w, l) = reveal_args(point);
        self.post(self.reveal, w, l);
    }
}

/// `(wParam, lParam)` of `DBB_REVEAL_TASKBAR` for "show": 1 for the primary taskbar, [`REVEAL_ON_POINT`] with the
/// point in `lParam` for the taskbar of a monitor.
fn reveal_args(point: Option<(i32, i32)>) -> (usize, isize) {
    match point {
        Some(p) => (REVEAL_ON_POINT, pack_point(p)),
        None => (1, 0),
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

#[cfg(test)]
mod tests {
    use super::*;
    use dbb_taskbar::supervise::unpack_point;

    #[test]
    fn a_reveal_request_names_the_monitor_or_the_primary() {
        assert_eq!(
            reveal_args(None),
            (1, 0),
            "wParam 1 is the old message: the primary taskbar"
        );
        let (w, l) = reveal_args(Some((2_560, 40)));
        assert_eq!(w, REVEAL_ON_POINT);
        assert_eq!(unpack_point(l), (2_560, 40));
    }
}

//! The UI child process `dbb-shell.exe` and the calls the guard makes about it (docs/shell-design.md 3.3, 3.4, W1):
//! spawn, process handle, stale `ABM_REMOVE`, the hang check and the restart hotkey. All blocking calls into other
//! processes run on short-lived worker threads and never on the loop thread.

use super::wnd;
use crate::events::WM_APP_UI_HANG_RESULT;
use crate::supervise::{HANG_CHECK_TIMEOUT_MS, HOTKEY_ID, SHELL_EXE, SHELL_WINDOW_CLASS};
use crate::Result;
use ::windows::core::{w, BOOL};
use ::windows::Win32::Foundation::{
    GetLastError, ERROR_ACCESS_DENIED, HANDLE, HWND, LPARAM, WAIT_OBJECT_0, WPARAM,
};
use ::windows::Win32::System::Threading::WaitForSingleObject;
use ::windows::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, UnregisterHotKey, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, MOD_WIN, VK_F5,
};
use ::windows::Win32::UI::Shell::{SHAppBarMessage, ABM_REMOVE, APPBARDATA};
use ::windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindowThreadProcessId, IsWindow, PostMessageW, RegisterWindowMessageW,
    SendMessageTimeoutW, SMTO_ABORTIFHUNG, WM_CLOSE, WM_NULL,
};
use std::mem::size_of;
use std::os::windows::io::AsRawHandle;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

/// How long the loop thread waits for the worker that removes stale app bars (explorer may be busy or hung).
const REMOVE_WAIT_MS: u64 = 500;

/// `dbb-shell.exe` next to the running `dbb.exe`, if it exists.
pub fn shell_path() -> Option<PathBuf> {
    let path = std::env::current_exe().ok()?.with_file_name(SHELL_EXE);
    path.is_file().then_some(path)
}

/// The running UI child. Dropping it closes our handle; it does not stop the process.
#[derive(Debug)]
pub struct UiChild {
    child: Child,
}

impl UiChild {
    /// `dbb-shell.exe --guard <hwnd>` (3.2): `guard_hwnd` is the guard's hidden window, the UI's mailbox.
    pub fn spawn(path: &std::path::Path, guard_hwnd: isize) -> Result<Self> {
        let child = Command::new(path)
            .arg("--guard")
            .arg(guard_hwnd.to_string())
            .stdin(Stdio::null())
            .spawn()?;
        Ok(Self { child })
    }

    pub fn pid(&self) -> u32 {
        self.child.id()
    }

    /// The process handle for the wait set (5.4 C). Valid while `self` lives.
    pub fn handle(&self) -> HANDLE {
        HANDLE(self.child.as_raw_handle())
    }

    /// The exit code once the process ended (`None` while it still runs).
    pub fn exit_code(&mut self) -> Option<u32> {
        self.child
            .try_wait()
            .ok()
            .flatten()
            .map(|s| s.code().map_or(1, |c| c as u32))
    }

    /// `TerminateProcess` with exit code 1. The handle then signals and the crash path runs.
    pub fn kill(&mut self) {
        if let Err(e) = self.child.kill() {
            log::debug!("UI kill: {e}"); // already gone
        }
    }

    /// Asks the UI to leave on its own: `WM_CLOSE` to its hidden main window (the shell's quit path: bars take their
    /// reservations back, the tray host is told, the process exits 0). `false` when no such window exists (yet).
    pub fn request_close(&self) -> bool {
        post_close_to_ui(self.pid())
    }

    /// Waits up to `ms` for the process to end, polling nothing: one kernel wait on its handle.
    pub fn wait_exit(&mut self, ms: u32) -> bool {
        if ms == 0 {
            return self.exit_code().is_some();
        }
        // SAFETY: the handle is ours and valid while `self` lives.
        let r = unsafe { WaitForSingleObject(self.handle(), ms) };
        r == WAIT_OBJECT_0
    }
}

/// Posts `WM_CLOSE` to the top-level window of class [`SHELL_WINDOW_CLASS`] that belongs to process `pid`. Only that
/// one window: the UI's other windows (the tray host forwards a `WM_CLOSE` to explorer) must never get it.
fn post_close_to_ui(pid: u32) -> bool {
    struct Search {
        pid: u32,
        posted: bool,
    }
    unsafe extern "system" fn each(h: HWND, lp: LPARAM) -> BOOL {
        // SAFETY: `lp` is the address of the `Search` the caller keeps alive during the synchronous enumeration.
        let search = unsafe { &mut *(lp.0 as *mut Search) };
        let raw = wnd::raw(h);
        if wnd::pid_tid(raw).0 == search.pid && wnd::class_name(raw) == SHELL_WINDOW_CLASS {
            // SAFETY: a post to a window that may vanish; that fails harmlessly.
            search.posted =
                unsafe { PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0)) }.is_ok();
            return BOOL(0);
        }
        BOOL(1)
    }
    let mut search = Search { pid, posted: false };
    // SAFETY: `search` outlives the call, which is synchronous; the callback only touches it.
    let _ = unsafe { EnumWindows(Some(each), LPARAM(&mut search as *mut Search as isize)) };
    search.posted
}

/// `ABM_REMOVE` for each HWND (3.4 step 1). Explorer accepts dead handles and removes the reservation of a live handle
/// owned by another process (spikes/appbar-probe, S1b). `SHAppBarMessage` is a synchronous call into explorer, so it
/// runs on a worker; the caller waits at most 500 ms. `true` when the worker finished in time.
pub fn remove_appbars(hwnds: Vec<isize>) -> bool {
    let (tx, rx) = mpsc::channel();
    let spawned = std::thread::Builder::new()
        .name("dbb-appbar-remove".into())
        .spawn(move || {
            for h in hwnds {
                let mut data = APPBARDATA {
                    cbSize: size_of::<APPBARDATA>() as u32,
                    hWnd: wnd::hwnd(h),
                    ..Default::default()
                };
                // SAFETY: `data` outlives the call and has `cbSize` and `hWnd` set as `ABM_REMOVE` requires.
                unsafe { SHAppBarMessage(ABM_REMOVE, &mut data) };
            }
            let _ = tx.send(());
        });
    match spawned {
        Ok(_) => rx
            .recv_timeout(Duration::from_millis(REMOVE_WAIT_MS))
            .is_ok(),
        Err(e) => {
            log::error!("cannot start the app-bar removal worker: {e}");
            false
        }
    }
}

/// The hang check of 3.4: `SendMessageTimeoutW(ui_hwnd, WM_NULL, SMTO_ABORTIFHUNG, 2000)` on a worker, then
/// `WM_APP_UI_HANG_RESULT` (`wParam` = `pid`, `lParam` = 1 when the UI did not answer) to the guard window. A window that
/// is gone, or one we may not message, is not "hung". `false` when the worker could not start.
pub fn start_hang_check(ui_hwnd: isize, pid: u32, guard_hwnd: isize) -> bool {
    std::thread::Builder::new()
        .name("dbb-ui-hang-check".into())
        .spawn(move || {
            let mut result = 0usize;
            // SAFETY: plain calls; `result` outlives the call; any window handle value is accepted.
            let hung = unsafe {
                let r = SendMessageTimeoutW(
                    wnd::hwnd(ui_hwnd),
                    WM_NULL,
                    WPARAM(0),
                    LPARAM(0),
                    SMTO_ABORTIFHUNG,
                    HANG_CHECK_TIMEOUT_MS,
                    Some(&mut result),
                );
                r.0 == 0
                    && IsWindow(Some(wnd::hwnd(ui_hwnd))).as_bool()
                    && GetLastError() != ERROR_ACCESS_DENIED
            };
            // SAFETY: plain call; the guard window may be gone, then it fails harmlessly.
            let _ = unsafe {
                PostMessageW(
                    Some(wnd::hwnd(guard_hwnd)),
                    WM_APP_UI_HANG_RESULT,
                    WPARAM(pid as usize),
                    LPARAM(isize::from(hung)),
                )
            };
        })
        .is_ok()
}

/// Tells every app to add its tray icons to explorer again (the UI hosted the notification area and died, 6.5): posts the
/// registered `TaskbarCreated` to every top-level window except those of this process (the guard treats `TaskbarCreated`
/// as a new explorer, which this is not, and would sweep for nothing; that is why this is not an `HWND_BROADCAST`).
/// `true` when the message is registered and the enumeration ran.
pub fn broadcast_taskbar_created_except_self() -> bool {
    // SAFETY: a plain call with a literal.
    let msg = unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) };
    if msg == 0 {
        return false;
    }
    unsafe extern "system" fn each(h: HWND, lp: LPARAM) -> BOOL {
        // SAFETY: `lp` is the address of the `(u32, u32)` the caller keeps alive during the synchronous enumeration.
        let (msg, own) = unsafe { *(lp.0 as *const (u32, u32)) };
        let mut pid = 0u32;
        // SAFETY: `h` is a window handle the system just gave us; `pid` outlives the call.
        unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
        if pid != own {
            // SAFETY: a post of a registered message to a top-level window; a window that went away fails harmlessly.
            let _ = unsafe { PostMessageW(Some(h), msg, WPARAM(0), LPARAM(0)) };
        }
        BOOL(1)
    }
    let args = (msg, std::process::id());
    // SAFETY: `args` outlives the call, which is synchronous; the callback only reads it.
    unsafe { EnumWindows(Some(each), LPARAM(&args as *const (u32, u32) as isize)) }.is_ok()
}

/// Ctrl+Shift+Win+F5 (3.4): restart the UI. Returns `false` when another program owns the combination.
pub fn register_hotkey(guard_hwnd: isize) -> bool {
    // SAFETY: our own window, a fixed id.
    unsafe {
        RegisterHotKey(
            Some(wnd::hwnd(guard_hwnd)),
            HOTKEY_ID as i32,
            MOD_CONTROL | MOD_SHIFT | MOD_WIN | MOD_NOREPEAT,
            u32::from(VK_F5.0),
        )
    }
    .is_ok()
}

pub fn unregister_hotkey(guard_hwnd: isize) {
    // SAFETY: our own window; fails harmlessly when nothing is registered.
    let _ = unsafe { UnregisterHotKey(Some(wnd::hwnd(guard_hwnd)), HOTKEY_ID as i32) };
}

//! The Win32 calls of the hook: load the cached DLL, find its procedure, install and remove the hook, and the elevation check.

use std::ffi::CString;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;

use windows::core::{PCSTR, PCWSTR};
use windows::Win32::Foundation::{
    CloseHandle, FreeLibrary, HINSTANCE, HMODULE, HWND, LPARAM, LRESULT, WPARAM,
};
use windows::Win32::Security::{GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_FLAGS};
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use windows::Win32::UI::WindowsAndMessaging::{
    GetWindowThreadProcessId, SetWindowsHookExW, UnhookWindowsHookEx, HHOOK, WH_CALLWNDPROCRET,
};

type HookProc = unsafe extern "system" fn(i32, WPARAM, LPARAM) -> LRESULT;

/// The loaded copy of the DLL and the address of its hook procedure. Freed when dropped (dbb's own mapping; explorer's is its
/// own).
pub struct HookLib {
    module: HMODULE,
    proc: HookProc,
}

impl HookLib {
    /// Loads the DLL at `path` (the cached copy, which the caller keeps open, shared for reading only, for as long as the
    /// library is used) and finds `dbb_tray_hook`.
    pub fn load(path: &Path) -> Result<Self, String> {
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        // SAFETY: a NUL-terminated absolute path. The DLL has no `DllMain` work of its own.
        let module = unsafe { LoadLibraryExW(PCWSTR(wide.as_ptr()), None, LOAD_LIBRARY_FLAGS(0)) }
            .map_err(|e| format!("LoadLibrary({}): {e}", path.display()))?;
        let name = CString::new(dbb_trayhook::HOOK_EXPORT).map_err(|e| e.to_string())?;
        // SAFETY: `module` is loaded; `name` is NUL-terminated.
        let Some(found) = (unsafe { GetProcAddress(module, PCSTR(name.as_ptr().cast())) }) else {
            // SAFETY: loaded above and not used again.
            let _ = unsafe { FreeLibrary(module) };
            return Err(format!(
                "{} has no export {}",
                path.display(),
                dbb_trayhook::HOOK_EXPORT
            ));
        };
        // SAFETY: the export is `dbb_tray_hook`, a `WH_CALLWNDPROCRET` procedure of exactly this signature (`dbb-trayhook`).
        let proc =
            unsafe { std::mem::transmute::<unsafe extern "system" fn() -> isize, HookProc>(found) };
        Ok(Self { module, proc })
    }

    /// Hooks thread `tid`: the system maps the DLL into its process and calls the procedure there.
    pub fn install(&self, tid: u32) -> Result<HHOOK, String> {
        // SAFETY: `proc` lives in the module we hold loaded for as long as this value lives; the thread id is any value.
        unsafe {
            SetWindowsHookExW(
                WH_CALLWNDPROCRET,
                Some(self.proc),
                Some(HINSTANCE(self.module.0)),
                tid,
            )
        }
        .map_err(|e| format!("SetWindowsHookEx(thread {tid}): {e}"))
    }
}

impl Drop for HookLib {
    fn drop(&mut self) {
        // SAFETY: loaded in `load`, and the hook (if any) is removed before the library is dropped.
        let _ = unsafe { FreeLibrary(self.module) };
    }
}

/// Removes a hook; `false` when the system says it is gone already (its thread ended with explorer).
pub fn remove(hook: HHOOK) -> bool {
    // SAFETY: a hook handle from `SetWindowsHookExW`; a handle that is gone fails harmlessly.
    unsafe { UnhookWindowsHookEx(hook) }.is_ok()
}

/// The thread of window `h` (0: none).
pub fn thread_of(h: isize) -> u32 {
    // SAFETY: any handle value is accepted.
    unsafe { GetWindowThreadProcessId(HWND(h as *mut _), None) }
}

/// Whether this process's token is elevated (`TokenElevation`). A token that cannot be read counts as elevated: the safe side
/// is no hook.
pub fn self_elevated() -> bool {
    let mut token = windows::Win32::Foundation::HANDLE::default();
    // SAFETY: the pseudo handle of this process; `token` is a live local, closed below.
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) }.is_err() {
        return true;
    }
    let mut info = TOKEN_ELEVATION::default();
    let mut returned = 0u32;
    // SAFETY: `info` is a live local of the size passed; `returned` receives the size.
    let read = unsafe {
        GetTokenInformation(
            token,
            TokenElevation,
            Some((&mut info as *mut TOKEN_ELEVATION).cast()),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut returned,
        )
    };
    // SAFETY: opened above and not used again.
    let _ = unsafe { CloseHandle(token) };
    read.is_err() || info.TokenIsElevated != 0
}

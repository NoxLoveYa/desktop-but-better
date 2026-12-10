//! Small window and process helpers used by the printers.

use windows::core::PWSTR;
use windows::Win32::Foundation::{CloseHandle, HWND};
use windows::Win32::Security::{GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY};
use windows::Win32::System::Threading::{
    OpenProcess, OpenProcessToken, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::WindowsAndMessaging::{GetClassNameW, GetWindowThreadProcessId};

pub fn class_of(hwnd: HWND) -> String {
    let mut buf = [0u16; 128];
    // SAFETY: the buffer outlives the call; an invalid window gives 0.
    let n = unsafe { GetClassNameW(hwnd, &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

pub fn pid_of(hwnd: HWND) -> u32 {
    let mut pid = 0;
    // SAFETY: `pid` outlives the call.
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    pid
}

/// The executable's file name, or `?` when the process cannot be opened.
pub fn exe_of(pid: u32) -> String {
    // SAFETY: handle closed below; the buffer outlives the call.
    unsafe {
        let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return "?".into();
        };
        let mut buf = [0u16; 520];
        let mut len = buf.len() as u32;
        let ok =
            QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len);
        let _ = CloseHandle(h);
        if ok.is_err() {
            return "?".into();
        }
        let full = String::from_utf16_lossy(&buf[..len as usize]);
        full.rsplit('\\').next().unwrap_or("?").to_string()
    }
}

/// `elevated`, `medium` or `token denied` (usually an elevated process seen from a medium one: UIPI applies).
pub fn elevation_hint(pid: u32) -> &'static str {
    // SAFETY: handles closed below; the out buffer is a TOKEN_ELEVATION of the stated size.
    unsafe {
        let Ok(p) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return "process denied";
        };
        let mut token = Default::default();
        let opened = OpenProcessToken(p, TOKEN_QUERY, &mut token);
        let _ = CloseHandle(p);
        if opened.is_err() {
            return "token denied";
        }
        let mut el = TOKEN_ELEVATION::default();
        let mut got = 0;
        let r = GetTokenInformation(
            token,
            TokenElevation,
            Some(&mut el as *mut _ as *mut _),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut got,
        );
        let _ = CloseHandle(token);
        match (r.is_ok(), el.TokenIsElevated) {
            (false, _) => "token unreadable",
            (true, 0) => "medium",
            _ => "elevated",
        }
    }
}

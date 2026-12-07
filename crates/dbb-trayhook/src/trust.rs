//! The Win32 calls that decide whether a window is dbb's observer: its class and the integrity level of its process.
//! Runs inside explorer: no allocation, no panic path (every pointer is null-checked, no indexing, no unchecked arithmetic).

use core::sync::atomic::{AtomicU32, Ordering};

use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND};
use windows::Win32::Security::{
    GetSidSubAuthority, GetSidSubAuthorityCount, GetTokenInformation, TokenIntegrityLevel, PSID,
    TOKEN_MANDATORY_LABEL, TOKEN_QUERY,
};
use windows::Win32::System::Threading::{
    GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId;

use crate::filter;

// `GetClassNameW` of the `windows` crate converts the buffer length with an `unwrap`, a panic path in explorer: the raw
// import has none. (`raw-dylib`: no import library is needed; the DLL imports `user32.dll`, a KnownDLL.)
#[link(name = "user32", kind = "raw-dylib")]
extern "system" {
    fn GetClassNameW(hwnd: HWND, class_name: *mut u16, max_count: i32) -> i32;
}

const CLASS_LEN: i32 = filter::CLASS_BUF as i32;

/// Whether `hwnd` is a window of class `name` (a handle that is no window has no class: `false`).
///
/// # Safety
/// Plain Win32 call with a live buffer.
pub unsafe fn has_class(hwnd: HWND, name: &str) -> bool {
    let mut buf = [0u16; filter::CLASS_BUF];
    // SAFETY: `buf` is a live buffer of the length it is told; any window handle value is accepted.
    let len = unsafe { GetClassNameW(hwnd, buf.as_mut_ptr(), CLASS_LEN) };
    filter::class_is(&buf, len, name)
}

/// The integrity level of the token `token`: the last sub-authority of its mandatory label's SID. `None` when it cannot be
/// read.
///
/// # Safety
/// `token` is a token handle with `TOKEN_QUERY`.
unsafe fn token_rid(token: HANDLE) -> Option<u32> {
    // 128 bytes, 8-aligned: a `TOKEN_MANDATORY_LABEL` and the SID after it (at most 68 bytes) fit.
    let mut buf = [0u64; 16];
    let mut returned = 0u32;
    // SAFETY: `buf` and `returned` are live locals of the sizes passed.
    unsafe {
        GetTokenInformation(
            token,
            TokenIntegrityLevel,
            Some(buf.as_mut_ptr().cast()),
            size_of_val(&buf) as u32,
            &mut returned,
        )
    }
    .ok()?;
    // SAFETY: the call filled `buf` with a `TOKEN_MANDATORY_LABEL` (aligned: `buf` is of `u64`), whose SID follows it in `buf`.
    let sid: PSID = unsafe { (*buf.as_ptr().cast::<TOKEN_MANDATORY_LABEL>()).Label.Sid };
    if sid.0.is_null() {
        return None;
    }
    // SAFETY: `sid` is a valid SID in `buf`; both results are pointers into it, null-checked before they are read.
    unsafe {
        let count = *GetSidSubAuthorityCount(sid).as_ref()?;
        let rid = GetSidSubAuthority(sid, u32::from(count.checked_sub(1)?));
        rid.as_ref().copied()
    }
}

/// The integrity level of the process behind `process` (`PROCESS_QUERY_LIMITED_INFORMATION`).
///
/// # Safety
/// `process` is a process handle with that right (the pseudo handle of this process too).
unsafe fn process_rid(process: HANDLE) -> Option<u32> {
    let mut token = HANDLE::default();
    // SAFETY: `token` is a live local, closed below when it was made.
    unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut token) }.ok()?;
    // SAFETY: just opened with `TOKEN_QUERY`.
    let rid = unsafe { token_rid(token) };
    // SAFETY: opened above and not used again.
    let _ = unsafe { CloseHandle(token) };
    rid
}

/// Explorer's own integrity level, read once (0: not read yet; no level is 0).
static OWN_RID: AtomicU32 = AtomicU32::new(0);

/// The integrity level of this process (explorer).
///
/// # Safety
/// Plain Win32 calls.
pub(crate) unsafe fn own_rid() -> Option<u32> {
    let known = OWN_RID.load(Ordering::Relaxed);
    if known != 0 {
        return Some(known);
    }
    // SAFETY: the pseudo handle of this process has every right a process has over itself.
    let rid = unsafe { process_rid(GetCurrentProcess()) }?;
    OWN_RID.store(rid, Ordering::Relaxed);
    Some(rid)
}

/// The integrity level of the process that owns window `hwnd`; `None` when it has no process or it cannot be read (a
/// process explorer may not open is not trusted).
///
/// # Safety
/// Plain Win32 calls.
pub(crate) unsafe fn window_rid(hwnd: HWND) -> Option<u32> {
    let mut pid = 0u32;
    // SAFETY: `pid` is a live local; any window handle value is accepted.
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    if pid == 0 {
        return None;
    }
    // SAFETY: a plain call; the handle is closed below.
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
    // SAFETY: opened with the right `process_rid` needs.
    let rid = unsafe { process_rid(process) };
    // SAFETY: opened above and not used again.
    let _ = unsafe { CloseHandle(process) };
    rid
}

/// Whether the window `hwnd` belongs to a process whose integrity level is at least explorer's ([`filter::rid_trusted`]).
///
/// # Safety
/// Plain Win32 calls.
pub unsafe fn owner_is_trusted(hwnd: HWND) -> bool {
    // SAFETY: plain calls.
    let (own, theirs) = unsafe { (own_rid(), window_rid(hwnd)) };
    matches!((own, theirs), (Some(own), Some(theirs)) if filter::rid_trusted(theirs, own))
}

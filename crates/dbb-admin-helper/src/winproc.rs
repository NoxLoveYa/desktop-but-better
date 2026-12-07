//! The small process facts the pipe code needs: an owned handle, a process's image path and session, the current user's SID.

use std::path::PathBuf;

use crate::policy::server_token_ok;
use windows::{
    core::PWSTR,
    Win32::{
        Foundation::{CloseHandle, LocalFree, HANDLE, HLOCAL},
        Security::{
            Authorization::ConvertSidToStringSidW, GetSidSubAuthority, GetSidSubAuthorityCount,
            GetTokenInformation, TokenElevation, TokenIntegrityLevel, TokenUser, TOKEN_ELEVATION,
            TOKEN_MANDATORY_LABEL, TOKEN_QUERY, TOKEN_USER,
        },
        System::{
            RemoteDesktop::ProcessIdToSessionId,
            Threading::{
                GetCurrentProcess, OpenProcess, OpenProcessToken, QueryFullProcessImageNameW,
                PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
            },
        },
    },
};

/// A handle that is closed on drop.
#[derive(Debug)]
pub struct Handle(pub HANDLE);

impl Handle {
    pub fn raw(&self) -> HANDLE {
        self.0
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: the handle is owned by this value and not used again.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

// SAFETY: a kernel handle is a plain number; the kernel serialises its use.
unsafe impl Send for Handle {}

/// The process with `pid`, opened for reading its image path and for waiting on it. `None` when it is gone or refused.
pub fn open_for_wait(pid: u32) -> Option<Handle> {
    // SAFETY: a plain call; the handle is wrapped at once.
    unsafe {
        OpenProcess(
            PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
            false,
            pid,
        )
    }
    .ok()
    .map(Handle)
}

/// The full image path of the process behind `process`.
pub fn image_of(process: &Handle) -> Option<String> {
    let mut buf = vec![0u16; 1024];
    let mut len = buf.len() as u32;
    // SAFETY: `buf` and `len` are live locals; `len` is the capacity in characters and is updated to the length written.
    unsafe {
        QueryFullProcessImageNameW(
            process.raw(),
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        )
    }
    .ok()?;
    Some(String::from_utf16_lossy(&buf[..len as usize]))
}

/// The image path of the process `pid`.
pub fn image_of_pid(pid: u32) -> Option<String> {
    image_of(&open_for_wait(pid)?)
}

/// The session of the process `pid`.
pub fn session_of(pid: u32) -> Option<u32> {
    let mut session = 0u32;
    // SAFETY: `session` is a live local the call writes through.
    unsafe { ProcessIdToSessionId(pid, &mut session) }
        .ok()
        .map(|()| session)
}

/// The token of this process, for a read.
fn own_token() -> Option<Handle> {
    let mut token = HANDLE::default();
    // SAFETY: `token` is a live local; the handle is wrapped at once.
    unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) }
        .ok()
        .map(|()| Handle(token))
}

/// This process's user as a SID string (`S-1-5-21-...`).
pub fn current_user_sid() -> Option<String> {
    let token = own_token()?;
    let mut needed = 0u32;
    // SAFETY: the size query: no buffer, the call reports the length it needs.
    let _ = unsafe { GetTokenInformation(token.raw(), TokenUser, None, 0, &mut needed) };
    // u64 elements: the buffer holds a TOKEN_USER, which needs pointer alignment.
    let mut buf = vec![0u64; (needed as usize).div_ceil(8).max(1)];
    // SAFETY: `buf` is at least `needed` bytes and aligned for TOKEN_USER; the SID the structure points at lives in `buf`.
    unsafe {
        GetTokenInformation(
            token.raw(),
            TokenUser,
            Some(buf.as_mut_ptr().cast()),
            (buf.len() * 8) as u32,
            &mut needed,
        )
        .ok()?;
        let user = &*buf.as_ptr().cast::<TOKEN_USER>();
        let mut text = PWSTR::null();
        ConvertSidToStringSidW(user.User.Sid, &mut text).ok()?;
        let s = text.to_string().ok();
        let _ = LocalFree(Some(HLOCAL(text.0.cast())));
        s
    }
}

/// Whether `token` is an elevated one (`TokenIsElevated`).
fn token_elevated(token: &Handle) -> Option<bool> {
    let mut elevation = TOKEN_ELEVATION::default();
    let mut returned = 0u32;
    // SAFETY: `elevation` is a live local of exactly the size passed.
    unsafe {
        GetTokenInformation(
            token.raw(),
            TokenElevation,
            Some((&mut elevation as *mut TOKEN_ELEVATION).cast()),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut returned,
        )
    }
    .ok()?;
    Some(elevation.TokenIsElevated != 0)
}

/// The integrity level of `token` as a RID (`0x2000` medium, `0x3000` high, `0x4000` system).
fn token_integrity_rid(token: &Handle) -> Option<u32> {
    let mut needed = 0u32;
    // SAFETY: the size query: no buffer, the call reports the length it needs.
    let _ = unsafe { GetTokenInformation(token.raw(), TokenIntegrityLevel, None, 0, &mut needed) };
    // u64 elements: the buffer holds a TOKEN_MANDATORY_LABEL, which needs pointer alignment.
    let mut buf = vec![0u64; (needed as usize).div_ceil(8).max(1)];
    // SAFETY: `buf` is at least `needed` bytes and aligned for the structure; the SID it points at lives in `buf`.
    unsafe {
        GetTokenInformation(
            token.raw(),
            TokenIntegrityLevel,
            Some(buf.as_mut_ptr().cast()),
            (buf.len() * 8) as u32,
            &mut needed,
        )
        .ok()?;
        let label = &*buf.as_ptr().cast::<TOKEN_MANDATORY_LABEL>();
        let sid = label.Label.Sid;
        let count = *GetSidSubAuthorityCount(sid);
        (count > 0).then(|| *GetSidSubAuthority(sid, u32::from(count) - 1))
    }
}

/// Whether this process runs with an elevated token.
pub fn is_elevated() -> bool {
    own_token().and_then(|t| token_elevated(&t)) == Some(true)
}

/// Whether the process `pid` runs with administrator rights: its token elevated and, when readable, at high integrity or
/// above ([`crate::policy::server_token_ok`]). A medium process may read this from a high one with
/// `PROCESS_QUERY_LIMITED_INFORMATION` and `TOKEN_QUERY`. `None` when the token cannot be read.
pub fn is_pid_elevated(pid: u32) -> Option<bool> {
    let process = open_for_wait(pid)?;
    let mut token = HANDLE::default();
    // SAFETY: `token` is a live local; the handle is wrapped at once.
    unsafe { OpenProcessToken(process.raw(), TOKEN_QUERY, &mut token) }.ok()?;
    let token = Handle(token);
    let elevated = token_elevated(&token)?;
    Some(server_token_ok(elevated, token_integrity_rid(&token)))
}
/// The path of the running program.
pub fn current_exe() -> Option<PathBuf> {
    std::env::current_exe().ok()
}

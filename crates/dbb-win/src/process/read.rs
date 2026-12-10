//! Reads on one open process: its path, creation time, memory, integrity level and whether it is critical.

use std::mem::size_of;
use std::sync::OnceLock;

use windows::{
    core::{BOOL, PWSTR},
    Win32::{
        Foundation::{CloseHandle, FILETIME, HANDLE, STILL_ACTIVE},
        Security::{
            GetSidSubAuthority, GetSidSubAuthorityCount, GetTokenInformation, TokenIntegrityLevel,
            TOKEN_MANDATORY_LABEL, TOKEN_QUERY,
        },
        System::{
            ProcessStatus::{
                GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX2,
            },
            RemoteDesktop::ProcessIdToSessionId,
            Threading::{
                GetCurrentProcess, GetCurrentProcessId, GetExitCodeProcess, GetProcessTimes,
                IsProcessCritical, OpenProcess, OpenProcessToken, QueryFullProcessImageNameW,
                PROCESS_ACCESS_RIGHTS, PROCESS_NAME_WIN32,
            },
        },
    },
};

/// An open process handle, closed on drop.
pub(super) struct Process(HANDLE);

impl Process {
    /// Opens `pid` with `access`; the error is the Win32 error code.
    pub(super) fn open(pid: u32, access: PROCESS_ACCESS_RIGHTS) -> Result<Self, u32> {
        // SAFETY: a plain call; the handle is owned by the returned guard.
        unsafe { OpenProcess(access, false, pid) }
            .map(Self)
            .map_err(|e| (e.code().0 & 0xFFFF) as u32)
    }

    pub(super) fn raw(&self) -> HANDLE {
        self.0
    }

    /// The creation time as a `FILETIME` value: the process's identity together with its pid.
    pub(super) fn created(&self) -> Option<u64> {
        let (mut created, mut a, mut b, mut c) = (
            FILETIME::default(),
            FILETIME::default(),
            FILETIME::default(),
            FILETIME::default(),
        );
        // SAFETY: the four FILETIMEs are live locals.
        unsafe { GetProcessTimes(self.0, &mut created, &mut a, &mut b, &mut c) }.ok()?;
        Some((u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime))
    }

    /// Whether the process has exited (its object may live on while some handle to it is open).
    pub(super) fn exited(&self) -> bool {
        let mut code = 0u32;
        // SAFETY: the handle is open; code is a live local.
        unsafe { GetExitCodeProcess(self.0, &mut code) }.is_ok() && code != STILL_ACTIVE.0 as u32
    }

    /// The full Win32 path of the image.
    pub(super) fn image_path(&self) -> Option<String> {
        let mut buf = vec![0u16; 1024];
        let mut len = buf.len() as u32;
        // SAFETY: `buf` holds `len` units; the call writes at most that many and sets `len` to the length written.
        unsafe {
            QueryFullProcessImageNameW(
                self.0,
                PROCESS_NAME_WIN32,
                PWSTR(buf.as_mut_ptr()),
                &mut len,
            )
        }
        .ok()?;
        Some(String::from_utf16_lossy(&buf[..len as usize]))
    }

    /// `IsProcessCritical`: `None` when it cannot answer.
    pub(super) fn critical(&self) -> Option<bool> {
        let mut critical = BOOL::default();
        // SAFETY: `critical` is a live local.
        unsafe { IsProcessCritical(self.0, &mut critical) }.ok()?;
        Some(critical.as_bool())
    }

    /// The memory in bytes and whether it is the private working set (Task Manager's "Memory" column) rather than the
    /// whole working set, the fallback.
    pub(super) fn memory(&self) -> Option<(u64, bool)> {
        let mut ex2 = PROCESS_MEMORY_COUNTERS_EX2 {
            cb: size_of::<PROCESS_MEMORY_COUNTERS_EX2>() as u32,
            ..Default::default()
        };
        // SAFETY: `ex2` is a live local of the size passed; the function takes the base type's pointer and fills as
        // many bytes as `cb` says (the documented way to ask for the extended structures).
        let private = unsafe {
            GetProcessMemoryInfo(
                self.0,
                (&mut ex2 as *mut PROCESS_MEMORY_COUNTERS_EX2).cast(),
                ex2.cb,
            )
        };
        if private.is_ok() {
            return Some((ex2.PrivateWorkingSetSize as u64, true));
        }
        let mut basic = PROCESS_MEMORY_COUNTERS {
            cb: size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
            ..Default::default()
        };
        // SAFETY: `basic` is a live local of the size passed.
        unsafe { GetProcessMemoryInfo(self.0, &mut basic, basic.cb) }.ok()?;
        Some((basic.WorkingSetSize as u64, false))
    }

    /// Whether the process runs above our integrity level. A process whose token cannot be read counts as above (what
    /// a medium program may open it can read; the protected ones are higher).
    pub(super) fn elevated(&self) -> bool {
        let mut token = HANDLE::default();
        // SAFETY: `token` is a live local, wrapped at once.
        if unsafe { OpenProcessToken(self.0, TOKEN_QUERY, &mut token) }.is_err() {
            return true;
        }
        let level = level_of(token);
        // SAFETY: the token was opened above and is closed once.
        let _ = unsafe { CloseHandle(token) };
        level.is_none_or(|l| l > own_level())
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        // SAFETY: the handle is ours and closed once.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

/// `SECURITY_MANDATORY_MEDIUM_RID`: assumed for our own level when it cannot be read.
const MEDIUM: u32 = 0x2000;

fn level_of(token: HANDLE) -> Option<u32> {
    let mut needed = 0u32;
    // SAFETY: the size query: no buffer, the call reports the length it needs.
    let _ = unsafe { GetTokenInformation(token, TokenIntegrityLevel, None, 0, &mut needed) };
    // u64 elements: the buffer holds a TOKEN_MANDATORY_LABEL, which needs pointer alignment.
    let mut buf = vec![0u64; (needed as usize).div_ceil(8).max(1)];
    // SAFETY: `buf` is at least `needed` bytes and aligned for the structure; the SID it points at lives in `buf`, and
    // the sub-authority pointer is read only after the count says one exists.
    unsafe {
        GetTokenInformation(
            token,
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

/// Our own integrity level, read once.
fn own_level() -> u32 {
    static OWN: OnceLock<u32> = OnceLock::new();
    *OWN.get_or_init(|| {
        let mut token = HANDLE::default();
        // SAFETY: `token` is a live local; it is closed below.
        if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) }.is_err() {
            return MEDIUM;
        }
        let level = level_of(token);
        // SAFETY: the token was opened above and is closed once.
        let _ = unsafe { CloseHandle(token) };
        level.unwrap_or(MEDIUM)
    })
}

/// The session of a process, `None` when it cannot be told.
pub(super) fn session_of(pid: u32) -> Option<u32> {
    let mut session = 0u32;
    // SAFETY: `session` is a live local.
    unsafe { ProcessIdToSessionId(pid, &mut session) }.ok()?;
    Some(session)
}

/// Our own pid.
pub(super) fn own_pid() -> u32 {
    // SAFETY: a plain call.
    unsafe { GetCurrentProcessId() }
}

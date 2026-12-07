//! Is a window's process elevated above dbb-shell? Read-only: the process is opened with
//! `PROCESS_QUERY_LIMITED_INFORMATION`, its token with `TOKEN_QUERY`, and the integrity level (`TokenIntegrityLevel`) is
//! compared with our own. A process that cannot even be opened for that (access denied) is treated as above us: it is
//! protected or higher. The answer is cached per process, keyed by the process's creation time so a reused process id
//! never inherits the answer of the process that had it.

use std::{cell::RefCell, collections::HashMap, sync::OnceLock};

use windows::Win32::{
    Foundation::{ERROR_ACCESS_DENIED, FILETIME, HANDLE},
    Security::{
        GetSidSubAuthority, GetSidSubAuthorityCount, GetTokenInformation, TokenIntegrityLevel,
        TOKEN_MANDATORY_LABEL, TOKEN_QUERY,
    },
    System::Threading::{
        GetCurrentProcess, GetProcessTimes, OpenProcess, OpenProcessToken,
        PROCESS_QUERY_LIMITED_INFORMATION,
    },
    UI::WindowsAndMessaging::GetWindowThreadProcessId,
};

use crate::apps::Hwnd;
use dbb_admin_helper::winproc::Handle;

/// `SECURITY_MANDATORY_MEDIUM_RID`: what an ordinary program runs at (and what is assumed when our own level cannot be read).
pub const MEDIUM: u32 = 0x2000;

/// What reading a process gave.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Read {
    /// The integrity level RID of its token.
    Level(u32),
    /// Windows refused to open it or its token for a read.
    Denied,
    /// It is gone (or cannot be told apart from gone).
    Gone,
}

/// Whether a process that read as `read` is above `own`. A refusal counts as above (nothing a medium program may open is
/// refused; the protected ones are higher); a process that is gone is not (its window is gone too).
pub fn classify(own: u32, read: Read) -> bool {
    match read {
        Read::Level(level) => level > own,
        Read::Denied => true,
        Read::Gone => false,
    }
}

/// The most answers kept; past it the cache starts over (a session sees a handful of processes, not thousands).
const CACHE_CAP: usize = 256;

/// Answers per process id, valid while the process's creation time is the one they were read at.
#[derive(Default)]
pub struct Cache {
    answers: HashMap<u32, (u64, bool)>,
}

impl Cache {
    /// The answer for `pid` started at `stamp`; `read` runs only when there is none for that process.
    pub fn get_or_read(&mut self, pid: u32, stamp: u64, read: impl FnOnce() -> bool) -> bool {
        if let Some(&(at, answer)) = self.answers.get(&pid) {
            if at == stamp {
                return answer;
            }
        }
        if self.answers.len() >= CACHE_CAP {
            self.answers.clear();
        }
        let answer = read();
        self.answers.insert(pid, (stamp, answer));
        answer
    }
}

thread_local! {
    /// The UI thread's answers (every activation runs there).
    static CACHE: RefCell<Cache> = RefCell::new(Cache::default());
}

/// The process of a window, `0` when it has none.
pub fn pid_of(h: Hwnd) -> u32 {
    let mut pid = 0u32;
    // SAFETY: a plain call with a handle by value; `pid` is a live local the call writes through.
    unsafe {
        GetWindowThreadProcessId(
            windows::Win32::Foundation::HWND(h as *mut _),
            Some(&mut pid),
        )
    };
    pid
}

fn level_of_token(token: &Handle) -> Option<u32> {
    let mut needed = 0u32;
    // SAFETY: the size query: no buffer, the call reports the length it needs.
    let _ = unsafe { GetTokenInformation(token.raw(), TokenIntegrityLevel, None, 0, &mut needed) };
    // u64 elements: the buffer holds a TOKEN_MANDATORY_LABEL, which needs pointer alignment.
    let mut buf = vec![0u64; (needed as usize).div_ceil(8).max(1)];
    // SAFETY: `buf` is at least `needed` bytes and aligned for the structure; the SID it points at lives in `buf`, and the
    // sub-authority pointers are read only after the count says one exists.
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

/// The integrity level of an open process.
fn read_process(process: HANDLE) -> Read {
    let mut token = HANDLE::default();
    // SAFETY: `token` is a live local; the handle is wrapped at once.
    if unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut token) }.is_err() {
        return Read::Denied;
    }
    level_of_token(&Handle(token)).map_or(Read::Denied, Read::Level)
}

/// Our own level, read once.
fn own_level() -> u32 {
    static OWN: OnceLock<u32> = OnceLock::new();
    *OWN.get_or_init(|| {
        let mut token = HANDLE::default();
        // SAFETY: `token` is a live local; the handle is wrapped at once.
        let opened = unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) };
        opened
            .ok()
            .and_then(|()| level_of_token(&Handle(token)))
            .unwrap_or(MEDIUM)
    })
}

fn creation_stamp(process: HANDLE) -> u64 {
    let (mut created, mut a, mut b, mut c) = (
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
    );
    // SAFETY: the four FILETIMEs are live locals.
    let ok = unsafe { GetProcessTimes(process, &mut created, &mut a, &mut b, &mut c) }.is_ok();
    if ok {
        (u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime)
    } else {
        0
    }
}

/// Whether the process `pid` runs above dbb-shell. Read-only; cached per process.
pub fn is_elevated(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    // SAFETY: a plain call; the handle is wrapped at once.
    let opened = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) };
    let process = match opened {
        Ok(h) => Handle(h),
        Err(e) => {
            let read = if e.code() == ERROR_ACCESS_DENIED.to_hresult() {
                Read::Denied
            } else {
                Read::Gone
            };
            return classify(own_level(), read);
        }
    };
    let stamp = creation_stamp(process.raw());
    CACHE.with(|c| {
        c.borrow_mut().get_or_read(pid, stamp, || {
            classify(own_level(), read_process(process.raw()))
        })
    })
}

#[cfg(test)]
mod tests;

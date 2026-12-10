//! The launcher's `kill` source: the programs running in this session, and the one ending call
//! (docs/launcher-extras.md §3.3). A snapshot on demand, no hook, no timer.
//!
//! Nothing on the deny list ([`is_denied`]) is ever listed, and [`end`] checks the same rules again at the moment of
//! ending, together with the process's creation time, so a stale listing or a reused pid never ends the wrong process.

mod deny;
mod desc;
mod read;

#[cfg(test)]
mod tests;

pub use deny::is_denied;

use windows::Win32::{
    Foundation::{CloseHandle, ERROR_ACCESS_DENIED, ERROR_INVALID_PARAMETER},
    System::{
        Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
            TH32CS_SNAPPROCESS,
        },
        Threading::{TerminateProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE},
    },
};

use deny::Facts;
use read::Process;

/// One process of this session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProcInfo {
    pub pid: u32,
    /// Creation time (`FILETIME`): the process's identity together with its pid.
    pub created: u64,
    /// The image file name, "chrome.exe".
    pub image: String,
    /// The full image path, when it could be read.
    pub path: Option<String>,
    /// The file's `FileDescription`, when it has one.
    pub description: Option<String>,
    /// Bytes: the private working set (Task Manager's "Memory"), else the working set.
    pub memory: Option<u64>,
    /// Runs above our integrity level (or its token cannot be read).
    pub elevated: bool,
}

/// Why a process was not ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EndError {
    /// It has exited, or its pid now belongs to another process.
    Gone,
    /// The deny rules forbid it (never listed, never ended).
    Denied,
    /// Windows refused (an elevated or protected process).
    AccessDenied,
    /// Another Win32 error.
    Other(u32),
}

/// The processes of our session that the deny rules allow, in snapshot order. 5 to 15 ms: for a worker thread.
pub fn list() -> Vec<ProcInfo> {
    let own = read::own_pid();
    let Some(session) = read::session_of(own) else {
        log::warn!("process list: own session unknown");
        return Vec::new();
    };
    snapshot()
        .into_iter()
        .filter_map(|(pid, image)| info(pid, own, session, image))
        .collect()
}

/// Ends `pid` if it is still the process created at `created` and the deny rules still allow it.
/// `TerminateProcess` is asynchronous: the process may still be exiting when this returns.
pub fn end(pid: u32, created: u64) -> Result<(), EndError> {
    let own = read::own_pid();
    if pid == 0 || pid == 4 || pid == own {
        return Err(EndError::Denied);
    }
    let process = Process::open(pid, PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION)
        .map_err(open_error)?;
    if process.created() != Some(created) || process.exited() {
        return Err(EndError::Gone);
    }
    let path = process.image_path();
    let image = path.as_deref().unwrap_or("");
    let facts = Facts {
        pid,
        own_pid: own,
        image,
        same_session: same_session(read::session_of(pid), read::session_of(own)),
        critical: process.critical(),
    };
    // A process whose image cannot be named is not ended: the name list could not be applied.
    if path.is_none() || !deny::allowed(&facts) {
        return Err(EndError::Denied);
    }
    // SAFETY: the handle is open with `PROCESS_TERMINATE`; the guard closes it.
    unsafe { TerminateProcess(process.raw(), 1) }.map_err(|e| {
        let code = (e.code().0 & 0xFFFF) as u32;
        if code == ERROR_ACCESS_DENIED.0 {
            EndError::AccessDenied
        } else {
            EndError::Other(code)
        }
    })
}

/// Whether a process is in our session: both sessions must be known and equal (two unreadable sessions say nothing).
fn same_session(process: Option<u32>, own: Option<u32>) -> bool {
    own.is_some() && process == own
}

fn open_error(code: u32) -> EndError {
    match code {
        c if c == ERROR_INVALID_PARAMETER.0 => EndError::Gone,
        c if c == ERROR_ACCESS_DENIED.0 => EndError::AccessDenied,
        c => EndError::Other(c),
    }
}

/// `(pid, image file name)` of every process.
fn snapshot() -> Vec<(u32, String)> {
    // SAFETY: a plain call; the handle is closed below.
    let Ok(snap) = (unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }) else {
        log::warn!("process list: CreateToolhelp32Snapshot failed");
        return Vec::new();
    };
    let mut entry = PROCESSENTRY32W {
        dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    let mut all = Vec::with_capacity(512);
    // SAFETY: `entry` is a live local with `dwSize` set; the snapshot handle is open.
    let mut more = unsafe { Process32FirstW(snap, &mut entry) }.is_ok();
    while more {
        let len = entry
            .szExeFile
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(entry.szExeFile.len());
        all.push((
            entry.th32ProcessID,
            String::from_utf16_lossy(&entry.szExeFile[..len]),
        ));
        // SAFETY: as above.
        more = unsafe { Process32NextW(snap, &mut entry) }.is_ok();
    }
    // SAFETY: the snapshot handle is ours and closed once.
    let _ = unsafe { CloseHandle(snap) };
    all
}

/// The listing entry of one snapshot row, `None` when the rules drop it or it is gone.
fn info(pid: u32, own: u32, session: u32, image: String) -> Option<ProcInfo> {
    // Cheap rejections first: no handle needed for them.
    if deny::is_denied(&image) || pid == 0 || pid == 4 || pid == own {
        return None;
    }
    let same_session = read::session_of(pid) == Some(session);
    if !same_session {
        return None;
    }
    let process = Process::open(pid, PROCESS_QUERY_LIMITED_INFORMATION).ok()?;
    // A process that has exited stays in the snapshot while some handle to it is open (right after an end).
    if process.exited() {
        return None;
    }
    let facts = Facts {
        pid,
        own_pid: own,
        image: &image,
        same_session,
        critical: process.critical(),
    };
    if !deny::allowed(&facts) {
        return None;
    }
    let path = process.image_path();
    Some(ProcInfo {
        pid,
        created: process.created()?,
        description: path.as_deref().and_then(desc::description),
        memory: process.memory().map(|(bytes, _)| bytes),
        elevated: process.elevated(),
        image,
        path,
    })
}

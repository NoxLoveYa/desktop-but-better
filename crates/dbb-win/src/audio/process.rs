//! The process behind an audio session: its image path and AUMID, and for a WebView2 helper the app that hosts it
//! (`docs/audio-items.md` 5.2, 6.1). Shared by the per-app volume, the mixer and the microphone.

use std::collections::HashMap;

use windows::{
    core::PWSTR,
    Win32::{
        Foundation::{CloseHandle, ERROR_SUCCESS, FILETIME, HANDLE},
        Storage::Packaging::Appx::GetApplicationUserModelId,
        System::{
            Diagnostics::ToolHelp::{
                CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
                TH32CS_SNAPPROCESS,
            },
            Threading::{
                GetProcessTimes, OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
                PROCESS_QUERY_LIMITED_INFORMATION,
            },
        },
    },
};

use super::app::Process;

/// The image whose audio belongs to the app that hosts it (new Teams plays in a WebView2 process).
const WEBVIEW_IMAGE: &str = "msedgewebview2.exe";
/// Parents followed at most.
const MAX_STEPS: usize = 4;

/// What the parent walk needs of one process.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Facts {
    pub pid: u32,
    pub parent: u32,
    /// The creation time (FILETIME as a number).
    pub created: u64,
    pub image: Option<String>,
}

fn is_webview(image: Option<&str>) -> bool {
    image
        .and_then(|i| i.rsplit(['\\', '/']).next())
        .is_some_and(|name| name.trim().eq_ignore_ascii_case(WEBVIEW_IMAGE))
}

/// The first process up the parent chain of the WebView2 process `start` that is not a WebView2 process. A parent counts
/// only when it was created before its child (a pid that was reused is younger), and at most [`MAX_STEPS`] parents are
/// followed. `None`: `start` is not a WebView2 process, the chain breaks, or it ends in more WebView2 processes.
pub(super) fn host_of(start: &Facts, lookup: impl Fn(u32) -> Option<Facts>) -> Option<Facts> {
    if !is_webview(start.image.as_deref()) {
        return None;
    }
    let mut child = start.clone();
    for _ in 0..MAX_STEPS {
        let parent = lookup(child.parent)?;
        if parent.created >= child.created || parent.pid == child.pid {
            return None;
        }
        if !is_webview(parent.image.as_deref()) {
            return Some(parent);
        }
        child = parent;
    }
    None
}

/// What matching needs of process `pid`: its image path and, for a packaged one, its AUMID. A WebView2 process answers
/// with the app that hosts it (its pid, image and AUMID), so a call in new Teams belongs to Teams.
pub(super) fn process_of(pid: u32) -> Process {
    let process = read_process(pid);
    if !is_webview(process.image.as_deref()) {
        return process;
    }
    match webview_host(pid) {
        Some(host) => read_process(host.pid),
        None => process,
    }
}

/// The image path of an open process.
fn image_of(handle: HANDLE) -> Option<String> {
    let mut path = [0u16; 1024];
    let mut len = path.len() as u32;
    // SAFETY: the buffer outlives the call and `len` is its capacity.
    unsafe {
        QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            PWSTR(path.as_mut_ptr()),
            &mut len,
        )
    }
    .ok()?;
    Some(String::from_utf16_lossy(&path[..len as usize]))
}

fn read_process(pid: u32) -> Process {
    let mut process = Process {
        pid,
        image: None,
        aumid: None,
    };
    // SAFETY: the handle is closed before returning; the buffers outlive the calls and the lengths are their capacities.
    unsafe {
        let Ok(handle) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return process;
        };
        process.image = image_of(handle);
        let mut id = [0u16; 130]; // APPLICATION_USER_MODEL_ID_MAX_LENGTH
        let mut len = id.len() as u32;
        if GetApplicationUserModelId(handle, &mut len, Some(PWSTR(id.as_mut_ptr())))
            == ERROR_SUCCESS
            && len >= 2
        {
            let s = String::from_utf16_lossy(&id[..len as usize - 1]);
            process.aumid = Some(s.trim().to_string()).filter(|s| !s.is_empty());
        }
        let _ = CloseHandle(handle);
    }
    process
}

/// The parent of every process, from one snapshot. Empty when the snapshot fails.
fn parents() -> HashMap<u32, u32> {
    let mut map = HashMap::new();
    // SAFETY: the snapshot handle is closed before returning; `entry` is the structure the calls fill, `dwSize` set.
    unsafe {
        let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return map;
        };
        let mut entry = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut more = Process32FirstW(snapshot, &mut entry).is_ok();
        while more {
            map.insert(entry.th32ProcessID, entry.th32ParentProcessID);
            more = Process32NextW(snapshot, &mut entry).is_ok();
        }
        let _ = CloseHandle(snapshot);
    }
    map
}

/// The creation time of `pid` (FILETIME as a number); `None` when the process cannot be opened or has gone. With the pid
/// it names one process for good (a pid is reused, a creation time is not).
pub(super) fn created_of(pid: u32) -> Option<u64> {
    // SAFETY: the handle is closed before returning; the structures are the call's out parameters.
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let (mut created, mut exit, mut kernel, mut user) = (
            FILETIME::default(),
            FILETIME::default(),
            FILETIME::default(),
            FILETIME::default(),
        );
        let times = GetProcessTimes(handle, &mut created, &mut exit, &mut kernel, &mut user);
        let _ = CloseHandle(handle);
        times.ok()?;
        Some((u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime))
    }
}

/// The facts of `pid` (`parent` from the snapshot); `None` when the process cannot be opened or has gone.
fn facts_of(pid: u32, parent: u32) -> Option<Facts> {
    // SAFETY: the handle is closed before returning; the structures are the calls' out parameters.
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let (mut created, mut exit, mut kernel, mut user) = (
            FILETIME::default(),
            FILETIME::default(),
            FILETIME::default(),
            FILETIME::default(),
        );
        let times = GetProcessTimes(handle, &mut created, &mut exit, &mut kernel, &mut user);
        let image = image_of(handle);
        let _ = CloseHandle(handle);
        times.ok()?;
        Some(Facts {
            pid,
            parent,
            created: (u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime),
            image,
        })
    }
}

fn webview_host(pid: u32) -> Option<Facts> {
    let parents = parents();
    let facts = |pid: u32| facts_of(pid, *parents.get(&pid)?);
    host_of(&facts(pid)?, facts)
}

#[cfg(test)]
mod tests;

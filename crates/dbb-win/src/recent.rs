//! The Recent folder: shortcut files, newest first, tracking policy (start-launcher.md A5).
//!
//! `FolderID_Recent` holds one `.lnk` per recently opened item. [`read`] lists it with one directory enumeration and reads
//! the newest few links as bytes; the shell parses them (`actions::lnk::parse`: no COM, no access to the target). The
//! targets are never checked for existence (a network path could hang). Nothing is logged but counts.
//!
//! [`tracking_on`] is the privacy gate: when Windows does not track recent items, the launcher shows no recent files.
//! It does not look at the launcher's own `launcher.recent_files` setting; the caller checks both.

use std::path::PathBuf;

use windows::{
    core::{w, PCWSTR, PWSTR},
    Win32::{
        Foundation::{ERROR_SUCCESS, HANDLE},
        Storage::FileSystem::{
            FindClose, FindExInfoBasic, FindExSearchNameMatch, FindFirstFileExW, FindNextFileW,
            FILE_ATTRIBUTE_DIRECTORY, FIND_FIRST_EX_LARGE_FETCH, WIN32_FIND_DATAW,
        },
        System::{
            Com::CoTaskMemFree,
            Registry::{
                RegGetValueW, HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD,
            },
        },
        UI::Shell::{FOLDERID_Recent, SHGetKnownFolderPath, KF_FLAG_DEFAULT},
    },
};

/// A link file larger than this is not a plain shortcut of a document; it is skipped (and never read).
const MAX_LINK_BYTES: u32 = 64 * 1024;

/// One shortcut of the Recent folder: its bytes, for the shell's `.lnk` reader.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecentLink {
    /// The link's file name without `.lnk`.
    pub file_name: String,
    pub bytes: Vec<u8>,
    /// Last write time, a `FILETIME` as one `i64`.
    pub modified: i64,
}

/// A listed link before its bytes are read.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Listed {
    file_name: String,
    path: PathBuf,
    modified: i64,
}

/// Whether Windows tracks recent items, as a pure decision over the registry values:
/// `policy_user` and `policy_machine` are `NoRecentDocsHistory` (policies, `Explorer` key; set and non-zero turns the
/// history off), `track_docs` is the Settings toggle `Start_TrackDocs` (`0` is off). A value that is absent counts as "on".
fn decide(policy_user: Option<u32>, policy_machine: Option<u32>, track_docs: Option<u32>) -> bool {
    let off = |v: Option<u32>| v.is_some_and(|v| v != 0);
    !(off(policy_user) || off(policy_machine) || track_docs == Some(0))
}

/// Newest first by write time (ties by name, so the order is stable), at most `max`.
fn sort_cap(mut list: Vec<Listed>, max: usize) -> Vec<Listed> {
    list.sort_by(|a, b| {
        b.modified
            .cmp(&a.modified)
            .then_with(|| a.file_name.cmp(&b.file_name))
    });
    list.truncate(max);
    list
}

/// `name` without a trailing `.lnk` (any case); `None` when it does not end in `.lnk` or has no name before it.
fn strip_lnk(name: &str) -> Option<&str> {
    let cut = name.len().checked_sub(4)?;
    let (stem, ext) = (name.get(..cut)?, name.get(cut..)?);
    (ext.eq_ignore_ascii_case(".lnk") && !stem.is_empty()).then_some(stem)
}

/// Whether Windows tracks recently opened items (policy `NoRecentDocsHistory`, toggle `Start_TrackDocs`).
pub fn tracking_on() -> bool {
    const POLICY: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Policies\Explorer");
    const ADVANCED: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced");
    decide(
        reg_dword(HKEY_CURRENT_USER, POLICY, w!("NoRecentDocsHistory")),
        reg_dword(HKEY_LOCAL_MACHINE, POLICY, w!("NoRecentDocsHistory")),
        reg_dword(HKEY_CURRENT_USER, ADVANCED, w!("Start_TrackDocs")),
    )
}

fn reg_dword(root: HKEY, key: PCWSTR, name: PCWSTR) -> Option<u32> {
    let mut value = 0u32;
    let mut len = size_of::<u32>() as u32;
    // SAFETY: the buffer is a `u32` and `len` says so; the strings are static.
    let r = unsafe {
        RegGetValueW(
            root,
            key,
            name,
            RRF_RT_REG_DWORD,
            None,
            Some((&raw mut value).cast()),
            Some(&mut len),
        )
    };
    (r == ERROR_SUCCESS).then_some(value)
}

/// The newest `max` links of the Recent folder, newest first. Files over 64 KB and files that cannot be read are skipped.
/// Blocking (one directory listing and up to `max` small reads): call it on a worker.
pub fn read(max: usize) -> Vec<RecentLink> {
    let Some(dir) = recent_dir() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for item in sort_cap(list(&dir), usize::MAX) {
        if out.len() >= max {
            break;
        }
        if let Ok(bytes) = std::fs::read(&item.path) {
            out.push(RecentLink {
                file_name: item.file_name,
                bytes,
                modified: item.modified,
            });
        }
    }
    log::debug!("recent: {} link(s) read", out.len());
    out
}

fn recent_dir() -> Option<PathBuf> {
    // SAFETY: a plain call; the string it returns is freed with `CoTaskMemFree` after it is copied.
    unsafe {
        let p: PWSTR = SHGetKnownFolderPath(&FOLDERID_Recent, KF_FLAG_DEFAULT, None).ok()?;
        let path = p.to_string().ok().map(PathBuf::from);
        CoTaskMemFree(Some(p.0.cast()));
        path
    }
}

/// Every `*.lnk` file of `dir` of at most 64 KB, with its write time. One enumeration, no file is opened.
fn list(dir: &std::path::Path) -> Vec<Listed> {
    let pattern: Vec<u16> = dir
        .join("*.lnk")
        .as_os_str()
        .to_string_lossy()
        .encode_utf16()
        .chain(Some(0))
        .collect();
    let mut data = WIN32_FIND_DATAW::default();
    // SAFETY: `pattern` is NUL-terminated and outlives the call; `data` is a `WIN32_FIND_DATAW`, as `FindExInfoBasic`
    // requires.
    let handle = unsafe {
        FindFirstFileExW(
            PCWSTR(pattern.as_ptr()),
            FindExInfoBasic,
            (&raw mut data).cast(),
            FindExSearchNameMatch,
            None,
            FIND_FIRST_EX_LARGE_FETCH,
        )
    };
    let Ok(handle) = handle else {
        return Vec::new();
    };
    let mut out = Vec::new();
    loop {
        if let Some(item) = listed(dir, &data) {
            out.push(item);
        }
        // SAFETY: `handle` is the open search handle and `data` the buffer it fills.
        if unsafe { FindNextFileW(handle, &mut data) }.is_err() {
            break;
        }
    }
    close(handle);
    out
}

fn close(handle: HANDLE) {
    // SAFETY: the handle came from `FindFirstFileExW` and is closed once.
    let _ = unsafe { FindClose(handle) };
}

fn listed(dir: &std::path::Path, data: &WIN32_FIND_DATAW) -> Option<Listed> {
    if data.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY.0 != 0
        || data.nFileSizeHigh != 0
        || data.nFileSizeLow > MAX_LINK_BYTES
    {
        return None;
    }
    let len = data
        .cFileName
        .iter()
        .position(|&u| u == 0)
        .unwrap_or(data.cFileName.len());
    let name = String::from_utf16_lossy(&data.cFileName[..len]);
    let file_name = strip_lnk(&name)?.to_string();
    let t = data.ftLastWriteTime;
    let modified = (i64::from(t.dwHighDateTime) << 32) | i64::from(t.dwLowDateTime);
    Some(Listed {
        file_name,
        path: dir.join(&name),
        modified,
    })
}

#[cfg(test)]
mod tests;

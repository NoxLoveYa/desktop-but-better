//! Reads for the launcher's Run command (docs/launcher-extras.md §3.2): environment expansion, whether a path exists,
//! the program names on the PATH and in App Paths for completion, and the two folders a launch needs.
//!
//! Nothing here starts anything. The environment is dbb-shell's own, fixed when it started (§3.2.1); only the PATH and
//! PATHEXT for completions are read from the registry (`sysenv`), so a change of them is seen.

mod sysenv;

#[cfg(test)]
mod tests;

pub use sysenv::{environment_path, environment_pathext};

use std::collections::HashSet;

use windows::{
    core::{PCWSTR, PWSTR},
    Win32::{
        Foundation::{ERROR_NO_MORE_ITEMS, MAX_PATH},
        Storage::FileSystem::{
            FindClose, FindExInfoBasic, FindExSearchNameMatch, FindFirstFileExW, FindNextFileW,
            GetDriveTypeW, GetFileAttributesW, FILE_ATTRIBUTE_DIRECTORY, FIND_FIRST_EX_LARGE_FETCH,
            INVALID_FILE_ATTRIBUTES, WIN32_FIND_DATAW,
        },
        System::{
            Com::CoTaskMemFree,
            Registry::{
                RegCloseKey, RegEnumKeyExW, RegOpenKeyExW, HKEY, HKEY_CURRENT_USER,
                HKEY_LOCAL_MACHINE, KEY_READ,
            },
            SystemInformation::GetSystemDirectoryW,
        },
        UI::Shell::{FOLDERID_Profile, SHGetKnownFolderPath, KF_FLAG_DEFAULT},
    },
};

/// `DRIVE_REMOTE` of `GetDriveTypeW`.
const DRIVE_REMOTE: u32 = 4;
/// The longest path Windows takes (§3.2.3).
const MAX_PATH_CHARS: usize = 32_767;
/// App Paths: the programs registered by name (`chrome.exe`, `excel.exe`).
const APP_PATHS: &str = "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\App Paths";

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

/// `ExpandEnvironmentStringsW`'s rule on this process's environment: every `%NAME%` with a defined variable becomes its
/// value, anything else stays as typed (`%nosuch%`, a lone `%`).
pub fn expand_env(s: &str) -> String {
    expand_with(s, |name| std::env::var(name).ok())
}

/// [`expand_env`] with the variable lookup given (pure).
pub(crate) fn expand_with(s: &str, lookup: impl Fn(&str) -> Option<String>) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(open) = rest.find('%') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        let Some(close) = after.find('%') else {
            out.push_str(&rest[open..]);
            return out;
        };
        let name = &after[..close];
        match Some(name).filter(|n| !n.is_empty()).and_then(&lookup) {
            Some(value) => out.push_str(&value),
            None => out.push_str(&rest[open..open + close + 2]),
        }
        rest = &after[close + 1..];
    }
    out.push_str(rest);
    out
}

/// Whether the path names an existing file or folder (`GetFileAttributesW`).
pub fn exists(path: &str) -> bool {
    if path.is_empty() {
        return false;
    }
    let w = wide(path);
    // SAFETY: `w` is a NUL-terminated wide string that outlives the call.
    unsafe { GetFileAttributesW(PCWSTR(w.as_ptr())) != INVALID_FILE_ATTRIBUTES }
}

/// `path` as the line's working directory sees it: a relative path joined to `dir` (a rooted or drive-qualified one stays
/// as typed, as `Path::join` keeps it), `path` itself without a directory (pure).
pub(crate) fn resolve(dir: Option<&str>, path: &str) -> String {
    match dir {
        Some(dir) if !path.is_empty() => std::path::Path::new(dir)
            .join(path)
            .to_string_lossy()
            .into_owned(),
        _ => path.to_owned(),
    }
}

/// [`exists`] for a path relative to `dir`, the folder the line runs in (the profile folder), not to dbb-shell's own
/// working directory.
pub fn exists_in(dir: Option<&str>, path: &str) -> bool {
    exists(&resolve(dir, path))
}

/// The folders of a `PATH`-style variable: split at `;`, trimmed, quotes removed, empties dropped (pure).
pub(crate) fn split_path_var(path_var: &str) -> Vec<String> {
    path_var
        .split(';')
        .map(|p| p.trim().trim_matches('"').trim())
        .filter(|p| !p.is_empty())
        .map(str::to_owned)
        .collect()
}

/// The extensions of a `PATHEXT` value, lower-case with the dot (pure).
pub(crate) fn split_pathext(pathext: &str) -> Vec<String> {
    pathext
        .split(';')
        .map(|e| e.trim().to_lowercase())
        .filter(|e| e.len() > 1 && e.starts_with('.'))
        .collect()
}

/// The file name without its extension when the extension is one of `exts` (lower-case, with the dot); `None`
/// otherwise (pure).
pub(crate) fn program_name<'a>(file: &'a str, exts: &[String]) -> Option<&'a str> {
    let dot = file.rfind('.')?;
    let ext = file[dot..].to_lowercase();
    (dot > 0 && exts.contains(&ext)).then(|| &file[..dot])
}

/// Whether the folder is one we read: an absolute local path (`C:\…`), not UNC, not on a network drive, not absurdly
/// long.
fn readable_folder(folder: &str) -> bool {
    let b = folder.as_bytes();
    if folder.len() > MAX_PATH_CHARS || b.len() < 3 || !b[0].is_ascii_alphabetic() || b[1] != b':' {
        return false;
    }
    let root = wide(&format!("{}:\\", b[0] as char));
    // SAFETY: `root` is a NUL-terminated wide string that outlives the call.
    unsafe { GetDriveTypeW(PCWSTR(root.as_ptr())) != DRIVE_REMOTE }
}

/// The names of the programs in the folders of `path_var`: files whose extension is in `pathext`, without it,
/// deduplicated case-insensitively (the first spelling wins), in PATH order. A folder that cannot be read is skipped.
pub fn program_names(path_var: &str, pathext: &str) -> Vec<String> {
    let exts = split_pathext(pathext);
    let mut seen = HashSet::new();
    let mut names = Vec::new();
    for folder in split_path_var(path_var) {
        if !readable_folder(&folder) {
            continue;
        }
        for_each_file(&folder, |file| {
            if let Some(name) = program_name(file, &exts) {
                if seen.insert(name.to_lowercase()) {
                    names.push(name.to_owned());
                }
            }
        });
    }
    names
}

/// Calls `f` with the name of each file (not folder) directly in `folder`.
fn for_each_file(folder: &str, mut f: impl FnMut(&str)) {
    let pattern = wide(&format!("{}\\*", folder.trim_end_matches('\\')));
    let mut data = WIN32_FIND_DATAW::default();
    // SAFETY: `pattern` is NUL-terminated and outlives the call; `data` is a live local of the type the info level
    // `FindExInfoBasic` fills.
    let found = unsafe {
        FindFirstFileExW(
            PCWSTR(pattern.as_ptr()),
            FindExInfoBasic,
            (&mut data as *mut WIN32_FIND_DATAW).cast(),
            FindExSearchNameMatch,
            None,
            FIND_FIRST_EX_LARGE_FETCH,
        )
    };
    let Ok(handle) = found else { return };
    loop {
        if data.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY.0 == 0 {
            let len = data
                .cFileName
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(data.cFileName.len());
            f(&String::from_utf16_lossy(&data.cFileName[..len]));
        }
        // SAFETY: the find handle is open; `data` is a live local.
        if unsafe { FindNextFileW(handle, &mut data) }.is_err() {
            break;
        }
    }
    // SAFETY: the find handle is ours and closed once.
    let _ = unsafe { FindClose(handle) };
}

/// The program names registered under App Paths in HKLM and HKCU, without `.exe` ("chrome", "excel"), deduplicated
/// case-insensitively.
pub fn app_paths() -> Vec<String> {
    let mut seen = HashSet::new();
    let mut names = Vec::new();
    for root in [HKEY_LOCAL_MACHINE, HKEY_CURRENT_USER] {
        for key in subkey_names(root, APP_PATHS) {
            let name = key
                .strip_suffix(".exe")
                .or_else(|| key.strip_suffix(".EXE"))
                .unwrap_or(&key);
            if !name.is_empty() && seen.insert(name.to_lowercase()) {
                names.push(name.to_owned());
            }
        }
    }
    names
}

/// The subkey names of `root\sub`; empty when the key does not open.
fn subkey_names(root: HKEY, sub: &str) -> Vec<String> {
    let sub = wide(sub);
    let mut key = HKEY::default();
    // SAFETY: `sub` is NUL-terminated; `key` is a live out slot, closed below.
    if unsafe { RegOpenKeyExW(root, PCWSTR(sub.as_ptr()), None, KEY_READ, &mut key) }.is_err() {
        return Vec::new();
    }
    let mut names = Vec::new();
    for index in 0.. {
        // 255 characters is the longest key name the registry allows.
        let mut buf = [0u16; 256];
        let mut len = buf.len() as u32;
        // SAFETY: `buf` holds `len` units; the key is open.
        let rc = unsafe {
            RegEnumKeyExW(
                key,
                index,
                Some(PWSTR(buf.as_mut_ptr())),
                &mut len,
                None,
                None,
                None,
                None,
            )
        };
        if rc == ERROR_NO_MORE_ITEMS {
            break;
        }
        if rc.is_ok() {
            names.push(String::from_utf16_lossy(&buf[..len as usize]));
        }
    }
    // SAFETY: the key was opened above and is closed once.
    let _ = unsafe { RegCloseKey(key) };
    names
}

/// The user's profile folder (`FOLDERID_Profile`): the directory Win+R runs in.
pub fn profile_dir() -> Option<String> {
    // SAFETY: the returned string is owned by us and freed below.
    let p = unsafe { SHGetKnownFolderPath(&FOLDERID_Profile, KF_FLAG_DEFAULT, None) }.ok()?;
    // SAFETY: `p` is a valid NUL-terminated string from the call above.
    let s = unsafe { p.to_string() }.ok();
    // SAFETY: allocated by the shell with the COM allocator; freed once.
    unsafe { CoTaskMemFree(Some(p.0.cast())) };
    s.filter(|s| !s.is_empty())
}

/// The System32 folder (`GetSystemDirectoryW`), never from the environment.
pub fn system_dir() -> Option<String> {
    let mut buf = [0u16; MAX_PATH as usize];
    // SAFETY: `buf` is a live local; the call writes at most its length.
    let len = unsafe { GetSystemDirectoryW(Some(&mut buf)) } as usize;
    (len > 0 && len < buf.len()).then(|| String::from_utf16_lossy(&buf[..len]))
}

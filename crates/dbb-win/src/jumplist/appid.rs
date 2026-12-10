//! The AppID of an app and the names of its jump list files (`docs/dock-extras.md` 3.2 and 3.3).
//!
//! The jump list files of an AppID are named by a CRC-64 of the AppID (undocumented [U]); the implicit AppID of an
//! unpackaged exe is its path with the longest matching known folder replaced by the folder's GUID (also [U]). Both are
//! pure; only [`known_folders`], [`directory`] and [`stamp`] ask the system.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use windows::{
    core::{GUID, PCWSTR},
    Win32::{
        Foundation::FILETIME,
        Storage::FileSystem::{
            GetFileAttributesExW, GetFileExInfoStandard, WIN32_FILE_ATTRIBUTE_DATA,
        },
        System::Com::CoTaskMemFree,
        UI::Shell::{
            FOLDERID_LocalAppData, FOLDERID_ProgramFilesCommonX64, FOLDERID_ProgramFilesCommonX86,
            FOLDERID_ProgramFilesX64, FOLDERID_ProgramFilesX86, FOLDERID_Recent,
            FOLDERID_RoamingAppData, FOLDERID_System, FOLDERID_SystemX86,
            FOLDERID_UserProgramFiles, FOLDERID_Windows, SHGetKnownFolderPath, KF_FLAG_DEFAULT,
        },
    },
};

/// The AppID of File Explorer [U].
pub const EXPLORER: &str = "Microsoft.Windows.Explorer";

/// The CRC-64 polynomial `0x92C64265D32139A4`, reflected (the table shifts right), start value all ones, no final xor [U; checked against the
/// owner's PC, see the test].
const POLY: u64 = 0x92C6_4265_D321_39A4;

fn table() -> &'static [u64; 256] {
    static TABLE: OnceLock<[u64; 256]> = OnceLock::new();
    TABLE.get_or_init(|| {
        let mut t = [0u64; 256];
        for (i, slot) in t.iter_mut().enumerate() {
            let mut crc = i as u64;
            for _ in 0..8 {
                crc = if crc & 1 != 0 {
                    (crc >> 1) ^ POLY
                } else {
                    crc >> 1
                };
            }
            *slot = crc;
        }
        t
    })
}

/// `c` in upper case when that is one character (`ß` and the like stay), as the system's per-character mapping does.
fn upper(c: char) -> char {
    let mut up = c.to_uppercase();
    match (up.next(), up.next()) {
        (Some(u), None) => u,
        _ => c,
    }
}

/// The 16 hex digits that name the jump list files of `app_id` (`<hash>.automaticDestinations-ms`): the CRC-64 of the
/// upper-cased AppID as UTF-16 little endian. Pure.
pub fn hash(app_id: &str) -> String {
    let table = table();
    let mut crc = !0u64;
    for unit in app_id.chars().map(upper).collect::<String>().encode_utf16() {
        for byte in unit.to_le_bytes() {
            crc = table[usize::from((crc as u8) ^ byte)] ^ (crc >> 8);
        }
    }
    format!("{crc:016x}")
}

/// `{XXXXXXXX-XXXX-XXXX-XXXX-XXXXXXXXXXXX}`, upper case.
fn braced(g: &GUID) -> String {
    format!(
        "{{{:08X}-{:04X}-{:04X}-{:02X}{:02X}-{:02X}{:02X}{:02X}{:02X}{:02X}{:02X}}}",
        g.data1,
        g.data2,
        g.data3,
        g.data4[0],
        g.data4[1],
        g.data4[2],
        g.data4[3],
        g.data4[4],
        g.data4[5],
        g.data4[6],
        g.data4[7]
    )
}

/// The part of `exe` after `folder`, when `folder` is a whole-component prefix of it (case-insensitive, either slash).
fn after_folder<'a>(exe: &'a str, folder: &str) -> Option<&'a str> {
    let folder = folder.trim_end_matches(['\\', '/']);
    if folder.is_empty() {
        return None;
    }
    let (head, tail) = exe.split_at_checked(folder.len())?;
    let norm = |c: char| if c == '/' { '\\' } else { upper(c) };
    let same = head.chars().map(norm).eq(folder.chars().map(norm));
    let rest = tail.strip_prefix(['\\', '/'])?;
    (same && !rest.is_empty()).then_some(rest)
}

/// The implicit AppID of the unpackaged exe at `exe`: the longest known folder that holds it, replaced by its GUID in
/// braces, then the rest of the path with backslashes (`{6D809377-...}\Notepad++\notepad++.exe`). The folder is matched
/// without regard to case; the rest keeps its case. `None` when no folder holds the exe. Pure.
pub fn implicit(exe: &str, folders: &[(GUID, String)]) -> Option<String> {
    let (guid, rest) = folders
        .iter()
        .filter_map(|(g, f)| {
            Some((
                g,
                after_folder(exe, f)?,
                f.trim_end_matches(['\\', '/']).len(),
            ))
        })
        .max_by_key(|(_, _, len)| *len)
        .map(|(g, rest, _)| (g, rest))?;
    Some(format!("{}\\{}", braced(guid), rest.replace('/', "\\")))
}

/// The folders [`implicit`] looks at, read once: Program Files (64 and 32 bit), Common Files (both), System32, SysWOW64,
/// Windows, the user's Programs folder, Local and Roaming AppData. A folder the system does not know is left out.
pub fn known_folders() -> &'static [(GUID, String)] {
    static FOLDERS: OnceLock<Vec<(GUID, String)>> = OnceLock::new();
    FOLDERS.get_or_init(|| {
        [
            FOLDERID_ProgramFilesX64,
            FOLDERID_ProgramFilesX86,
            FOLDERID_ProgramFilesCommonX64,
            FOLDERID_ProgramFilesCommonX86,
            FOLDERID_System,
            FOLDERID_SystemX86,
            FOLDERID_Windows,
            FOLDERID_UserProgramFiles,
            FOLDERID_LocalAppData,
            FOLDERID_RoamingAppData,
        ]
        .iter()
        .filter_map(|id| Some((*id, known_folder_path(id)?)))
        .collect()
    })
}

fn known_folder_path(id: &GUID) -> Option<String> {
    // SAFETY: the returned string is copied and freed at once.
    unsafe {
        let p = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as *const _));
        s
    }
}

/// `%APPDATA%\Microsoft\Windows\Recent`, read once.
fn recent_dir() -> Option<&'static Path> {
    static DIR: OnceLock<Option<PathBuf>> = OnceLock::new();
    DIR.get_or_init(|| known_folder_path(&FOLDERID_Recent).map(PathBuf::from))
        .as_deref()
}

/// Which of the two jump list files.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    /// `AutomaticDestinations\<hash>.automaticDestinations-ms`: the compound file with the `DestList`.
    Automatic,
    /// `CustomDestinations\<hash>.customDestinations-ms`.
    Custom,
}

impl Part {
    fn folder_and_ext(self) -> (&'static str, &'static str) {
        match self {
            Self::Automatic => ("AutomaticDestinations", "automaticDestinations-ms"),
            Self::Custom => ("CustomDestinations", "customDestinations-ms"),
        }
    }
}

/// The path of the jump list file of `app_id` (it may not exist). `None` when the Recent folder is unknown.
pub fn file(app_id: &str, part: Part) -> Option<PathBuf> {
    let (folder, ext) = part.folder_and_ext();
    Some(
        recent_dir()?
            .join(folder)
            .join(format!("{}.{ext}", hash(app_id))),
    )
}

/// The folder of a part's files (`AutomaticDestinations` or `CustomDestinations`).
pub fn directory(part: Part) -> Option<PathBuf> {
    Some(recent_dir()?.join(part.folder_and_ext().0))
}

/// The write times of the two files of an AppID as FILETIME values; `None` for a file that does not exist. One
/// `GetFileAttributesExW` each: this is also the cheap "has a file" test of the AppID candidates and the cache key.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stamp {
    pub automatic: Option<u64>,
    pub custom: Option<u64>,
}

impl Stamp {
    /// Neither file exists.
    pub fn is_empty(&self) -> bool {
        self.automatic.is_none() && self.custom.is_none()
    }
}

/// The write time of `path` as a FILETIME value, `None` when it is not there.
pub fn write_time(path: &Path) -> Option<u64> {
    let wide: Vec<u16> = std::os::windows::ffi::OsStrExt::encode_wide(path.as_os_str())
        .chain(Some(0))
        .collect();
    let mut data = WIN32_FILE_ATTRIBUTE_DATA::default();
    // SAFETY: `wide` is nul terminated and outlives the call; `data` is the structure the info level asks for.
    unsafe {
        GetFileAttributesExW(
            PCWSTR(wide.as_ptr()),
            GetFileExInfoStandard,
            std::ptr::from_mut(&mut data).cast(),
        )
        .ok()?;
    }
    let FILETIME {
        dwLowDateTime: low,
        dwHighDateTime: high,
    } = data.ftLastWriteTime;
    Some(u64::from(high) << 32 | u64::from(low))
}

/// The [`Stamp`] of `app_id`.
pub fn stamp(app_id: &str) -> Stamp {
    let time = |part| file(app_id, part).and_then(|p| write_time(&p));
    Stamp {
        automatic: time(Part::Automatic),
        custom: time(Part::Custom),
    }
}

#[cfg(test)]
mod tests;

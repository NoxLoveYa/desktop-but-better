//! The pins of the Windows taskbar in the taskbar's own order, and packaged apps too.
//!
//! Where explorer keeps them [U: undocumented, found by reading this PC's registry]: `HKCU\Software\Microsoft\Windows\
//! CurrentVersion\Explorer\Taskband`, value `FavoritesResolve`. It is a run of records, each `u32 size` and then a
//! complete shell link (`size` bytes, the format `lnk.rs` reads), one record per pin, left to right on the taskbar.
//! A classic app's record carries its AUMID in the property store, and its ID list ends in the name of the `.lnk` in
//! `...\User Pinned\TaskBar` (or `...\ImplicitAppShortcuts\<hash>`), which has the target path; a packaged app
//! (Arc, Dia, Terminal) has an AUMID, `Package_hash!App`, and no file at all, which is why the `.lnk` folder alone
//! misses it. The sibling value `Favorites` holds the same pins as bare ID lists; it is not read.
//!
//! The pure part ([`parse_records`], [`pins_from`]) is unit-tested; [`read_value`] is the registry call.

use std::path::{Path, PathBuf};

use dbb_config::Pin;
use windows::{
    core::w,
    Win32::{
        Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS},
        System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_BINARY},
    },
};

use super::lnk::{self, ParsedLink};
use super::pins;

/// A record is a few KB; a megabyte is not one. The whole value is capped too.
const MAX_RECORD: usize = 1 << 20;

/// The links of the `FavoritesResolve` value, in pin order. A record that is not a shell link is skipped; a size that
/// does not fit ends the run.
pub fn parse_records(bytes: &[u8]) -> Vec<ParsedLink> {
    let mut out = Vec::new();
    let mut pos = 0usize;
    while let Some(size) = bytes
        .get(pos..pos + 4)
        .and_then(|s| s.try_into().ok())
        .map(u32::from_le_bytes)
    {
        let size = size as usize;
        let start = pos + 4;
        let Some(record) = bytes
            .get(start..start.saturating_add(size))
            .filter(|_| size > 0 && size <= MAX_RECORD)
        else {
            break;
        };
        if let Some(link) = lnk::parse(record) {
            out.push(link);
        }
        pos = start + size;
    }
    out
}

/// The raw `FavoritesResolve` value. `Ok(None)` when the value (or the key) does not exist, so a PC that never pinned
/// anything is told apart from a read that failed.
pub fn read_value() -> Result<Option<Vec<u8>>, String> {
    let key = w!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\Taskband");
    let name = w!("FavoritesResolve");
    let mut len = 0u32;
    // SAFETY: the first call only asks for the size; the buffer of the second is `len` bytes, as the call is told.
    unsafe {
        let r = RegGetValueW(
            HKEY_CURRENT_USER,
            key,
            name,
            RRF_RT_REG_BINARY,
            None,
            None,
            Some(&mut len),
        );
        if r == ERROR_FILE_NOT_FOUND {
            return Ok(None);
        }
        if r != ERROR_SUCCESS {
            return Err(format!("RegGetValueW: error {}", r.0));
        }
        let mut buf = vec![0u8; len as usize];
        let r = RegGetValueW(
            HKEY_CURRENT_USER,
            key,
            name,
            RRF_RT_REG_BINARY,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut len),
        );
        if r != ERROR_SUCCESS {
            return Err(format!("RegGetValueW: error {}", r.0));
        }
        buf.truncate(len as usize);
        Ok(Some(buf))
    }
}

/// A `.lnk` of a taskbar folder.
#[derive(Clone, Debug)]
pub struct FileLink {
    pub path: PathBuf,
    pub link: ParsedLink,
}

/// The `.lnk` files of `dir` and, when `nested`, of its sub-folders one level down (`ImplicitAppShortcuts` keeps the
/// links of pins whose app has no shortcut of its own, one folder per link). Unreadable and non-link files are skipped.
pub fn read_links(dir: &Path, nested: bool) -> Vec<FileLink> {
    let mut files: Vec<PathBuf> = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    for e in entries.filter_map(Result::ok) {
        let p = e.path();
        if p.is_dir() && nested {
            if let Ok(inner) = std::fs::read_dir(&p) {
                files.extend(inner.filter_map(Result::ok).map(|e| e.path()));
            }
        } else {
            files.push(p);
        }
    }
    files.retain(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("lnk")) && p.is_file());
    files.sort_by_key(|p| p.file_name().map(|n| n.to_string_lossy().to_lowercase()));
    files
        .into_iter()
        .filter_map(|path| {
            let ok = std::fs::metadata(&path).is_ok_and(|m| m.len() <= MAX_RECORD as u64);
            let link = ok
                .then(|| std::fs::read(&path).ok())
                .flatten()
                .as_deref()
                .and_then(lnk::parse)?;
            Some(FileLink { path, link })
        })
        .collect()
}

/// A record of a classic app is a link to the pin's own `.lnk` file: its target is that file.
fn is_link_file(target: &str) -> bool {
    target.trim().to_ascii_lowercase().ends_with(".lnk")
}

/// The record and its file as one link: the file knows the target and the arguments; the AUMID is the file's, else the
/// record's, else the packaged AUMID found in the record's ID list.
fn merged(record: &ParsedLink, file: Option<&ParsedLink>) -> ParsedLink {
    let own = record
        .target
        .as_deref()
        .filter(|t| !is_link_file(t))
        .map(str::to_string);
    let from_file = |f: fn(&ParsedLink) -> Option<String>| file.and_then(f);
    ParsedLink {
        target: own.or_else(|| from_file(|f| f.target.clone())),
        args: record
            .args
            .clone()
            .or_else(|| from_file(|f| f.args.clone())),
        name: record
            .name
            .clone()
            .or_else(|| from_file(|f| f.name.clone())),
        aumid: record
            .aumid
            .clone()
            .or_else(|| from_file(|f| f.aumid.clone()))
            .or_else(|| record.list_aumid.clone())
            .filter(|a| !a.is_empty()),
        ..ParsedLink::default()
    }
}

/// The file `record` stands for: the one it links to, else the one whose name its ID list ends in (the list may carry
/// stray characters in front of the name, so the file name only has to be the end of the text), else the one with the
/// same AUMID.
fn file_of<'a>(record: &ParsedLink, files: &'a [FileLink]) -> Option<&'a FileLink> {
    let lower = |s: &str| s.replace('/', "\\").to_lowercase();
    let name = |f: &FileLink| {
        f.path
            .file_name()
            .map(|n| n.to_string_lossy().to_lowercase())
            .unwrap_or_default()
    };
    if let Some(t) = record
        .target
        .as_deref()
        .filter(|t| is_link_file(t))
        .map(lower)
    {
        if let Some(f) = files.iter().find(|f| lower(&f.path.to_string_lossy()) == t) {
            return Some(f);
        }
    }
    if let Some(listed) = record.list_file.as_deref().map(str::to_lowercase) {
        if let Some(f) = files
            .iter()
            .find(|f| !name(f).is_empty() && listed.ends_with(&name(f)))
        {
            return Some(f);
        }
    }
    let aumid = record
        .aumid
        .as_deref()
        .or(record.list_aumid.as_deref())
        .filter(|a| !a.is_empty())?;
    files.iter().find(|f| {
        f.link
            .aumid
            .as_deref()
            .is_some_and(|a| a.eq_ignore_ascii_case(aumid))
    })
}

/// The pins of the taskbar in its order: one per record, completed from the matching `.lnk` (target, arguments, name).
/// A packaged app without a file is named by `app_name` (the apps folder's name for its AUMID). A record with nothing
/// to start it by is left out; so is a repeat of an app already listed.
pub fn pins_from(
    records: &[ParsedLink],
    files: &[FileLink],
    env: &dyn Fn(&str) -> Option<String>,
    app_name: &dyn Fn(&str) -> Option<String>,
) -> Vec<Pin> {
    let mut out: Vec<Pin> = Vec::new();
    for record in records {
        let file = file_of(record, files);
        let link = merged(record, file.map(|f| &f.link));
        let name = file
            .and_then(|f| f.path.file_stem().map(|s| s.to_string_lossy().into_owned()))
            .or_else(|| link.aumid.as_deref().and_then(app_name))
            .filter(|n| !n.trim().is_empty());
        let Some(pin) = pins::pin_from_parts(&link, name, file.map(|f| f.path.as_path()), env)
        else {
            continue;
        };
        pins::add_pin(&mut out, pin);
    }
    out
}

#[cfg(test)]
mod tests;

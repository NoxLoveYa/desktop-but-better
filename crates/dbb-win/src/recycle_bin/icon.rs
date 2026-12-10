//! The Recycle Bin's two icons (`docs/dock-extras.md` 5.2): where Windows keeps them, so the dock can read each state
//! once under its own key (the shared cache's key by identity froze the first state it saw).
//!
//! Order: `HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\CLSID\{645FF040-…}\DefaultIcon` (what Windows 11 reads
//! and what icon themes write), then `HKCR\CLSID\{645FF040-…}\DefaultIcon`, each with the values `empty` and `full`;
//! then `%SystemRoot%\System32\imageres.dll` at `-55` (empty) and `-54` (full). A location whose file does not exist
//! falls through to the next source.

use windows::{
    core::{w, PCWSTR},
    Win32::System::Registry::{
        RegGetValueW, HKEY, HKEY_CLASSES_ROOT, HKEY_CURRENT_USER, RRF_RT_REG_EXPAND_SZ,
        RRF_RT_REG_SZ,
    },
};

const USER_KEY: PCWSTR = w!(
    r"Software\Microsoft\Windows\CurrentVersion\Explorer\CLSID\{645FF040-5081-101B-9F08-00AA002F954E}\DefaultIcon"
);
const CLASS_KEY: PCWSTR = w!(r"CLSID\{645FF040-5081-101B-9F08-00AA002F954E}\DefaultIcon");

const FALLBACK_FILE: &str = r"%SystemRoot%\System32\imageres.dll";
const FALLBACK_EMPTY: i32 = -55;
const FALLBACK_FULL: i32 = -54;

/// An icon resource: a file and the icon's index in it (negative: a resource id).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IconLocation {
    pub path: String,
    pub index: i32,
}

/// The icon of each state of the bin.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BinIcons {
    pub empty: IconLocation,
    pub full: IconLocation,
}

/// Where the bin's `empty` and `full` icons live on this PC. Reads the registry and checks the files exist; call it
/// once (and again when the shell reports an icon change), not per frame.
pub fn default_icons() -> BinIcons {
    BinIcons {
        empty: locate(w!("empty"), FALLBACK_EMPTY),
        full: locate(w!("full"), FALLBACK_FULL),
    }
}

fn locate(value: PCWSTR, fallback_index: i32) -> IconLocation {
    let sources = [
        reg_string(HKEY_CURRENT_USER, USER_KEY, value),
        reg_string(HKEY_CLASSES_ROOT, CLASS_KEY, value),
    ];
    resolve(sources, (FALLBACK_FILE, fallback_index), |path| {
        std::path::Path::new(path).is_file()
    })
}

/// The first source that parses and whose file exists, else the fallback (its variables expanded).
pub(super) fn resolve(
    sources: [Option<String>; 2],
    fallback: (&str, i32),
    exists: impl Fn(&str) -> bool,
) -> IconLocation {
    sources
        .iter()
        .flatten()
        .filter_map(|text| parse_location(text))
        .find(|loc| exists(&loc.path))
        .unwrap_or_else(|| IconLocation {
            path: expand_env(fallback.0, system_var),
            index: fallback.1,
        })
}

/// Parses a `DefaultIcon` value: `path,index`, `"path",index`, `"path,index"` or a bare `path` (index 0). Environment
/// variables in the path are expanded. `None` for an empty path.
pub fn parse_location(text: &str) -> Option<IconLocation> {
    let text = text.trim();
    let (file, index) = match text.rsplit_once(',') {
        Some((file, tail)) if tail.trim().is_empty() => (file, 0),
        Some((file, tail)) => match tail.trim().trim_matches('"').parse::<i32>() {
            Ok(index) => (file, index),
            Err(_) => (text, 0),
        },
        None => (text, 0),
    };
    let file = file.trim().trim_matches('"').trim();
    if file.is_empty() {
        return None;
    }
    Some(IconLocation {
        path: expand_env(file, system_var),
        index,
    })
}

fn system_var(name: &str) -> Option<String> {
    std::env::var(name).ok()
}

/// Replaces `%NAME%` with `lookup(NAME)`; an unknown name, an unmatched `%` and `%%` stay as written.
pub(super) fn expand_env(text: &str, lookup: impl Fn(&str) -> Option<String>) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        match after.find('%') {
            Some(end) if end > 0 => match lookup(&after[..end]) {
                Some(value) => {
                    out.push_str(&value);
                    rest = &after[end + 1..];
                }
                None => {
                    out.push('%');
                    rest = after;
                }
            },
            _ => {
                out.push('%');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// A string value (`REG_SZ`, or `REG_EXPAND_SZ` expanded by the API); `None` when missing or empty.
fn reg_string(root: HKEY, key: PCWSTR, name: PCWSTR) -> Option<String> {
    let flags = RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ;
    let mut bytes = 0u32;
    // SAFETY: the first call only asks for the size; the strings are static.
    let r = unsafe { RegGetValueW(root, key, name, flags, None, None, Some(&mut bytes)) };
    if r.is_err() || bytes < 2 {
        return None;
    }
    let mut buf = vec![0u16; (bytes as usize).div_ceil(2)];
    let mut len = (buf.len() * 2) as u32;
    // SAFETY: `buf` holds `len` bytes; the strings are static.
    let r = unsafe {
        RegGetValueW(
            root,
            key,
            name,
            flags,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut len),
        )
    };
    if r.is_err() {
        return None;
    }
    let chars = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    let text = String::from_utf16_lossy(&buf[..chars]);
    (!text.trim().is_empty()).then_some(text)
}

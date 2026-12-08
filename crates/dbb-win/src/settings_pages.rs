//! Finding the Settings page XML files and resolving their indirect strings (start-launcher.md A4.3).
//!
//! The Settings app ships its search index as `%WINDIR%\ImmersiveControlPanel\Settings\AllSystemSettings_*.xml`
//! (undocumented format; the parser is `dbb_launcher::settings_index`). Its titles and keywords are indirect resource
//! strings such as `@{windows?ms-resource://Windows.UI.SettingsAppThreshold/SearchResources/<id>/Description}`. [`resolve`]
//! turns one into text in the user's display language. Blocking; call it on a worker.

use std::path::PathBuf;

use windows::{
    core::HSTRING,
    Win32::{System::SystemInformation::GetWindowsDirectoryW, UI::Shell::SHLoadIndirectString},
};

/// The Settings app's own resource file, relative to the Windows directory.
const SETTINGS_PRI: &str =
    r"SystemResources\Windows.UI.SettingsAppThreshold\Windows.UI.SettingsAppThreshold.pri";
const INDEX_DIR: &str = r"ImmersiveControlPanel\Settings";

/// Whether `name` is `AllSystemSettings_*.xml` (any case).
fn is_index_file(name: &str) -> bool {
    const PREFIX: &str = "AllSystemSettings_";
    const SUFFIX: &str = ".xml";
    name.len() > PREFIX.len() + SUFFIX.len()
        && name
            .get(..PREFIX.len())
            .is_some_and(|p| p.eq_ignore_ascii_case(PREFIX))
        && name
            .get(name.len() - SUFFIX.len()..)
            .is_some_and(|s| s.eq_ignore_ascii_case(SUFFIX))
}

/// The same string aimed at the Settings app's resource file: `@{<anything>?<ref>}` becomes `@{<pri>?<ref>}` and a bare
/// `ms-resource:...` becomes `@{<pri>?ms-resource:...}`. `None` for any other shape.
fn pri_form(indirect: &str, pri: &str) -> Option<String> {
    let s = indirect.trim();
    if let Some(inner) = s.strip_prefix("@{").and_then(|r| r.strip_suffix('}')) {
        let (_, reference) = inner.split_once('?')?;
        return reference
            .starts_with("ms-resource:")
            .then(|| format!("@{{{pri}?{reference}}}"));
    }
    s.starts_with("ms-resource:")
        .then(|| format!("@{{{pri}?{s}}}"))
}

fn windows_dir() -> Option<PathBuf> {
    let mut buf = [0u16; 260];
    // SAFETY: the buffer is writable for its length.
    let n = unsafe { GetWindowsDirectoryW(Some(&mut buf)) } as usize;
    (n > 0 && n < buf.len()).then(|| PathBuf::from(String::from_utf16_lossy(&buf[..n])))
}

/// The Settings index files on this PC (`AllSystemSettings_*.xml`), sorted by name. Empty when the folder is missing.
pub fn files() -> Vec<PathBuf> {
    let Some(dir) = windows_dir().map(|w| w.join(INDEX_DIR)) else {
        return Vec::new();
    };
    let Ok(read) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out: Vec<PathBuf> = read
        .filter_map(Result::ok)
        .filter(|e| e.file_name().to_str().is_some_and(is_index_file))
        .map(|e| e.path())
        .collect();
    out.sort();
    out
}

/// The text of an indirect resource string in the user's display language: `SHLoadIndirectString` first, then the same
/// reference against the Settings app's own `.pri` file. `None` when neither gives a non-empty text.
pub fn resolve(indirect: &str) -> Option<String> {
    load(indirect).or_else(|| {
        let pri = windows_dir()?.join(SETTINGS_PRI);
        load(&pri_form(indirect, pri.to_str()?)?)
    })
}

fn load(source: &str) -> Option<String> {
    let mut buf = [0u16; 1024];
    // SAFETY: the source outlives the call; the buffer is writable for its length.
    unsafe { SHLoadIndirectString(&HSTRING::from(source), &mut buf, None) }.ok()?;
    let len = buf.iter().position(|&u| u == 0).unwrap_or(buf.len());
    let text = String::from_utf16_lossy(&buf[..len]);
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_string())
}

#[cfg(test)]
mod tests;

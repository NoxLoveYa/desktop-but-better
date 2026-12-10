//! Finding the Settings page XML files and resolving their indirect strings (start-launcher.md §4.3).
//!
//! The Settings app ships its search index as `%WINDIR%\ImmersiveControlPanel\Settings\AllSystemSettings_*.xml`
//! (undocumented format; the parser is `dbb_launcher::settings_index`). Its titles and keywords are indirect resource
//! strings such as `@{windows?ms-resource://Windows.UI.SettingsAppThreshold/SearchResources/<id>/Description}`. [`resolve`]
//! turns one into text in the user's display language. Blocking; call it on a worker.

use std::path::{Path, PathBuf};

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

/// The string `SHLoadIndirectString` may be given for `indirect`, or `None` when it must not be loaded. `windir` is the
/// Windows directory (from `GetWindowsDirectoryW`, never from an environment variable).
///
/// `@{...}` package references and bare `ms-resource:` references pass unchanged. `@<file>,<id>` loads a resource from a
/// file, so the file must be a bare name (found by the system's own search) or an absolute path under `windir`; a leading
/// `%windir%` or `%SystemRoot%` is replaced by `windir` here, any other `%` variable, a relative path with directories,
/// a `..` segment and a second reference (`@@a,-1@b,-2`) are refused.
fn vet(indirect: &str, windir: &str) -> Option<String> {
    let s = indirect.trim();
    let Some(rest) = s.strip_prefix('@') else {
        return Some(s.to_string());
    };
    if rest.starts_with('{') {
        return Some(s.to_string());
    }
    let (file, id) = rest.rsplit_once(',')?;
    if file.is_empty() || id.is_empty() || file.contains('@') {
        return None;
    }
    let file = ["%windir%", "%systemroot%"]
        .iter()
        .find(|var| {
            file.get(..var.len())
                .is_some_and(|p| p.eq_ignore_ascii_case(var))
        })
        .map_or_else(
            || file.to_string(),
            |var| format!("{}{}", windir.trim_end_matches('\\'), &file[var.len()..]),
        );
    if file.contains('%') {
        return None;
    }
    let norm = file.replace('/', "\\").to_ascii_lowercase();
    if norm.split('\\').any(|part| part == "..") {
        return None;
    }
    let has_dir = norm.contains('\\') || norm.contains(':');
    let under_windir = {
        let root = format!("{}\\", windir.trim_end_matches('\\').to_ascii_lowercase());
        norm.starts_with(&root) && !norm.starts_with(r"\\")
    };
    (!has_dir || under_windir).then(|| format!("@{file},{id}"))
}

/// [`vet`] for a string that any process can write (a session's display name): only `@{...}` package references and a
/// file under `<windir>\System32` (`@%SystemRoot%\System32\x.dll,-1`, case-insensitive, after the expansion) pass. A bare
/// name such as `@foo.dll,-1` would load whatever the system search finds first, and the rest of `windir` holds folders
/// users can write to (`Temp`, `Tasks`).
fn vet_untrusted(indirect: &str, windir: &str) -> Option<String> {
    let safe = vet(indirect, windir)?;
    if safe.starts_with("@{") {
        return Some(safe);
    }
    let system32 = format!(
        "{}\\system32\\",
        windir.trim_end_matches('\\').to_ascii_lowercase()
    );
    let norm = safe.replace('/', "\\").to_ascii_lowercase();
    norm.strip_prefix('@')?
        .starts_with(&system32)
        .then_some(safe)
}

/// The text of an indirect resource string in the user's display language: `SHLoadIndirectString` first, then the same
/// reference against the Settings app's own `.pri` file. `None` when neither gives a non-empty text, or when the string
/// is refused ([`vet`]: a resource file outside `%WINDIR%`).
///
/// The input must come from the system index (the Settings `AllSystemSettings_*.xml` files), never from the user, an
/// app or the network: `SHLoadIndirectString` loads the module a string names. A string an app wrote (a session's name)
/// goes to [`resolve_untrusted`]. One string holds one reference; a multi-reference string (`@@a,-1@b,-2`) is split by
/// the caller and each part resolved on its own.
pub fn resolve(indirect: &str) -> Option<String> {
    let windir = windows_dir()?;
    let safe = vet(indirect, windir.to_str()?)?;
    resolve_vetted(&safe, &windir)
}

/// [`resolve`] for a string any process can write, such as the display name of an audio session: `None` unless it is a
/// package reference or a file under `System32` ([`vet_untrusted`]), so no module an app chose is ever loaded.
pub fn resolve_untrusted(indirect: &str) -> Option<String> {
    let windir = windows_dir()?;
    let safe = vet_untrusted(indirect, windir.to_str()?)?;
    resolve_vetted(&safe, &windir)
}

fn resolve_vetted(safe: &str, windir: &Path) -> Option<String> {
    load(safe).or_else(|| {
        let pri = windir.join(SETTINGS_PRI);
        load(&pri_form(safe, pri.to_str()?)?)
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

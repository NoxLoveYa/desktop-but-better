//! Small path facts the launcher shares: what counts as a file path, a folder, a name.
//!
//! The launcher takes paths from the apps folder, from recent-file links and from its own panel. Only a local or UNC
//! file path may reach "Run as administrator" and "Show in Explorer"; a URL, a `shell:` name, a parsing name
//! (`::{CLSID}`) or a device path is never one.

use std::path::Path;

/// Whether `path` is a local (`C:\...`) or UNC (`\\server\share\...`) file path, as text. Device paths (`\\.\`,
/// `\\?\`), URLs, `shell:` names and anything with a control character or a quote are not.
pub(super) fn is_file_path(path: &str) -> bool {
    if path.chars().any(|c| c.is_control() || c == '"') {
        return false;
    }
    let bytes = path.as_bytes();
    if let Some(rest) = path.strip_prefix(r"\\") {
        return !rest.is_empty() && !rest.starts_with(['.', '?', '\\']);
    }
    matches!(bytes, [drive, b':', b'\\' | b'/', ..] if drive.is_ascii_alphabetic())
}

/// The kind of a tile or catalog key (`app`, `set`, `cpl`, `place`, `act`, `file`), for log lines: the rest of a key can
/// be a user's file path, which the log never holds.
pub(super) fn kind_of(key: &str) -> &str {
    match key.split_once(':') {
        Some((kind @ ("app" | "set" | "cpl" | "place" | "act" | "file"), _)) => kind,
        _ => "unknown",
    }
}

/// The folder a file path is in (`C:\a\b.txt` gives `C:\a`); empty for a path without one.
pub(super) fn folder_of(path: &str) -> String {
    Path::new(path)
        .parent()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// The file name of a path without its extension (`C:\a\notepad.exe` gives `notepad`); `None` for a path without one.
pub(super) fn stem_of(path: &str) -> Option<String> {
    Path::new(path)
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .filter(|s| !s.is_empty())
}

/// The extension of a path without the dot, lower-case; `None` when there is none.
pub(super) fn extension_of(path: &str) -> Option<String> {
    Path::new(path)
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .filter(|e| !e.is_empty())
}

#[cfg(test)]
mod tests;

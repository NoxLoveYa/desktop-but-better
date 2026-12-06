//! The file: where it lives, atomic write, read-modify-write of one key, reload for the watch.

use std::fmt;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::json::{apply_changes, changed_keys, parse, Parsed};
use crate::Settings;

/// Why a read or a write failed. A bad value is never an error (it is a warning in `Parsed`).
#[derive(Debug)]
pub enum Error {
    Io {
        path: PathBuf,
        source: io::Error,
    },
    /// The text is not JSON (a hand edit in progress, a truncated file).
    Json(String),
    /// The text is JSON but not an object.
    NotObject,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Io { path, source } => write!(f, "{}: {source}", path.display()),
            Error::Json(e) => write!(f, "settings.json is not valid JSON: {e}"),
            Error::NotObject => f.write_str("settings.json: expected an object"),
        }
    }
}

impl std::error::Error for Error {}

/// `%LOCALAPPDATA%\desktop-but-better` (the data folder of phase 1), `None` when `LOCALAPPDATA` is not set. This is
/// the folder the shell watches.
pub fn settings_dir() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("desktop-but-better"))
}

/// `settings_dir()\settings.json`.
pub fn settings_path() -> Option<PathBuf> {
    settings_dir().map(|d| d.join("settings.json"))
}

fn io_err(path: &Path, source: io::Error) -> Error {
    Error::Io {
        path: path.to_path_buf(),
        source,
    }
}

/// Reads and parses the file. A missing file gives the defaults (no warnings). A file that is not a JSON object is
/// an `Err`; the caller keeps what it has (reload) or starts with the defaults (first start).
pub fn load(path: &Path) -> Result<Parsed, Error> {
    match std::fs::read_to_string(path) {
        Ok(text) => parse(&text),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Parsed {
            settings: Settings::default(),
            warnings: Vec::new(),
        }),
        Err(e) => Err(io_err(path, e)),
    }
}

/// Writes `text` to a temp file next to `path` (named after the process, so two writers never share one), flushes it
/// to disk and renames it over `path`. A reader sees the old file or the new one, never half of it. Creates the
/// folder.
pub fn atomic_write(path: &Path, text: &str) -> Result<(), Error> {
    let dir = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(dir).map_err(|e| io_err(dir, e))?;
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "settings.json".into());
    let tmp = dir.join(format!("{name}.{}.tmp", std::process::id()));
    let result = (|| {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(text.as_bytes())?;
        f.sync_all()?;
        drop(f);
        std::fs::rename(&tmp, path)
    })();
    if let Err(e) = result {
        let _ = std::fs::remove_file(&tmp);
        return Err(io_err(path, e));
    }
    Ok(())
}

/// Re-reads the file, applies `f`, writes it back atomically and returns the settings as they read back. Only the
/// keys `f` changed are written (a missing file or key stays missing while `f` leaves it at its default); everything
/// else in the file, unknown keys included, stays as it was. A file that exists but is not a JSON object is left
/// alone and the call fails (the user may be mid-edit; never overwrite it). Nothing is written when the text does not
/// change, so a no-op never wakes the other process.
///
/// This is "each re-reads before it writes one key" of 7.1. Two writers can still race between the read and the
/// rename; the loser's key is lost, which is acceptable for a UI setting.
pub fn update(path: &Path, f: impl FnOnce(&mut Settings)) -> Result<Settings, Error> {
    let old_text = match std::fs::read_to_string(path) {
        Ok(t) => Some(t),
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => return Err(io_err(path, e)),
    };
    let (before, mut root) = match &old_text {
        Some(t) => {
            let parsed = parse(t)?;
            let Ok(Value::Object(root)) = serde_json::from_str::<Value>(t) else {
                return Err(Error::NotObject);
            };
            (parsed.settings, root)
        }
        None => (Settings::default(), serde_json::Map::new()),
    };
    let mut settings = before.clone();
    f(&mut settings);
    // Only the keys `f` changed go into the file; defaults the file does not mention stay unwritten.
    apply_changes(&mut root, &before, &settings);
    // No file and nothing to say: no file (the defaults are the file).
    if old_text.is_none() && root.is_empty() {
        return Ok(settings);
    }
    let mut text = serde_json::to_string_pretty(&Value::Object(root)).unwrap_or_default();
    text.push('\n');
    if old_text.as_deref() != Some(text.as_str()) {
        atomic_write(path, &text)?;
    }
    Ok(parse(&text)?.settings)
}

/// The shell's reaction to a change notification: re-read the file; when the settings differ from `current`,
/// replace `current` and return the dotted keys that changed (empty = nothing to apply, e.g. the notification was for
/// another file in the folder). On an error `current` stays and the error is returned (log it, wait for the next
/// notification).
pub fn reload(path: &Path, current: &mut Settings) -> Result<Vec<String>, Error> {
    let new = load(path)?.settings;
    let keys = changed_keys(current, &new);
    if !keys.is_empty() {
        *current = new;
    }
    Ok(keys)
}

#[cfg(test)]
mod tests;

//! The file: where it lives, atomic write, read-modify-write of one key, reload for the watch.

use std::fmt;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use serde_json::Value;

use crate::json::{apply_changes, changed_keys, parse, Parsed};
use crate::{Settings, FILE_VERSION};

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
        Ok(text) => {
            let parsed = parse(&text)?;
            log_warnings(&parsed.warnings);
            Ok(parsed)
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Parsed {
            settings: Settings::default(),
            warnings: Vec::new(),
        }),
        Err(e) => Err(io_err(path, e)),
    }
}

/// Logs the warnings of a file read, once: a line already logged by the last read is not logged again (a reload of an
/// unchanged bad value would repeat it for ever).
fn log_warnings(warnings: &[String]) {
    static LAST: Mutex<Vec<String>> = Mutex::new(Vec::new());
    let mut last = LAST.lock().unwrap_or_else(PoisonError::into_inner);
    for line in warnings.iter().filter(|l| !last.contains(l)) {
        log::warn!("settings.json: {line}");
    }
    last.clear();
    last.extend_from_slice(warnings);
}

/// The unique name of the temp file of one write: process, thread and a counter, so no two writers (two threads of one
/// process included) ever share one.
fn temp_name(name: &str) -> String {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let thread = format!("{:?}", std::thread::current().id());
    let thread: String = thread.chars().filter(char::is_ascii_digit).collect();
    format!(
        "{name}.{}.{thread}.{}.tmp",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    )
}

/// Deletes the temp files of earlier writes of `path` that a crash left behind (`<file name>.*.tmp` next to it) and that
/// are older than `min_age`. A live write's temp file exists for milliseconds, so an age of a minute never meets one.
pub fn remove_stale_temp_files(path: &Path, min_age: Duration) {
    let (Some(dir), Some(name)) = (path.parent(), path.file_name()) else {
        return;
    };
    let prefix = format!("{}.", name.to_string_lossy());
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let file = entry.file_name().to_string_lossy().into_owned();
        if !(file.starts_with(&prefix) && file.ends_with(".tmp")) {
            continue;
        }
        let old_enough = entry
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.elapsed().ok())
            .is_some_and(|age| age >= min_age);
        if old_enough {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// Writes `text` to a temp file next to `path` (its name is unique per write, so two writers never share one), flushes
/// it to disk and renames it over `path`. A reader sees the old file or the new one, never half of it. Creates the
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
    let tmp = dir.join(temp_name(&name));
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
/// This is "each re-reads before it writes one key" of 7.1. Threads of one process are serialised (the whole read,
/// change and write holds one lock). Two processes can still race between the read and the rename; the loser's key is
/// lost, which is acceptable for a UI setting.
///
/// `f` runs with that lock held: it must not call into this store (`update`, `update_keys`), or it deadlocks.
pub fn update(path: &Path, f: impl FnOnce(&mut Settings)) -> Result<Settings, Error> {
    update_keys(path, &[], f)
}

/// [`update`] that also writes the dotted keys in `forced` when `f` leaves them at the value the file reads as. That is
/// how a bad or clamped value in the file (`blur: 99` reads as 40) is rewritten when the user picks 40.
///
/// `f` runs with the store's lock held: it must not call into this store (`update`, `update_keys`), or it deadlocks.
pub fn update_keys(
    path: &Path,
    forced: &[&str],
    f: impl FnOnce(&mut Settings),
) -> Result<Settings, Error> {
    static LOCK: Mutex<()> = Mutex::new(());
    let _held = LOCK.lock().unwrap_or_else(PoisonError::into_inner);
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
    apply_changes(&mut root, &before, &settings, forced);
    // No file and nothing to say: no file (the defaults are the file).
    if old_text.is_none() && root.is_empty() {
        return Ok(settings);
    }
    let mut text = to_text(&root);
    if old_text.as_deref() != Some(text.as_str()) {
        // A write stamps the format version when the file has none (a no-op write is not worth a stamp).
        if !root.contains_key("version") {
            root.insert("version".into(), Value::from(FILE_VERSION));
            text = to_text(&root);
        }
        atomic_write(path, &text)?;
    }
    Ok(parse(&text)?.settings)
}

fn to_text(root: &serde_json::Map<String, Value>) -> String {
    let mut text = serde_json::to_string_pretty(root).unwrap_or_default();
    text.push('\n');
    text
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

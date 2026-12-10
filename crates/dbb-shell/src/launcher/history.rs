//! The usage history file (`docs/start-launcher.md` 4.1): what the user picked, for the ranking.
//!
//! `%LOCALAPPDATA%\desktop-but-better\launcher-history.json`, not `settings.json` (a pick must not reload every
//! setting). Written with `dbb_config::atomic_write` 5 s after the last pick or when the panel closes, always from the
//! app's deadline (`Launcher::deadline`, `on_deadline`), never from a timer of its own. A file over 256 KB, and one
//! `Usage::from_json` refuses (damaged, or not version 1), is left alone: the history starts empty in memory, nothing
//! is written until the user picks something, and then the old file is kept beside the new one as `.bad` (when it cannot
//! be kept, nothing is written). A file that cannot be opened now is not damaged: the history starts empty and the first
//! pick writes a new file. `launcher.history` off: nothing is recorded, memory is cleared and the file and its `.bad` copy are
//! deleted. File paths are never stored: only app, Settings, Control Panel and place keys are recorded (a place key is a fixed id such as `place:downloads`).

use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use dbb_launcher::usage::Usage;

/// The file's name in the settings folder.
pub(super) const FILE_NAME: &str = "launcher-history.json";
/// A history file larger than this is not read (the cap of 500 items and 300 picks is far below it).
const MAX_BYTES: u64 = 256 * 1024;
/// The time after the last pick before the file is written.
const WRITE_DELAY: Duration = Duration::from_secs(5);
/// The keys a pick may record (`file:` and `act:` keys never do).
const RECORDED: [&str; 4] = ["app:", "set:", "cpl:", "place:"];

/// What reading the file gave.
enum Loaded {
    /// No file, or one that could not be opened now (a sharing violation or a scan by another program passes; the file
    /// is not judged by it).
    Missing,
    /// A readable history.
    Usage(Usage),
    /// A file that is too large, whose text cannot be read or is not version 1: left alone.
    Damaged,
}

fn read_file(file: &Path) -> Loaded {
    let mut text = String::new();
    let file_handle = match std::fs::File::open(file) {
        Ok(f) => f,
        Err(e) => {
            if e.kind() != std::io::ErrorKind::NotFound {
                log::warn!("launcher history: {}: {e}; read as empty", file.display());
            }
            return Loaded::Missing;
        }
    };
    // One byte past the cap tells a file that is too large from one that is exactly at it.
    let read = file_handle.take(MAX_BYTES + 1).read_to_string(&mut text);
    if read.map_or(true, |n| n as u64 > MAX_BYTES) {
        log::warn!(
            "launcher history: {} is unreadable or too large; left alone",
            file.display()
        );
        return Loaded::Damaged;
    }
    match Usage::from_json(&text) {
        Some(usage) => Loaded::Usage(usage),
        None => {
            log::warn!(
                "launcher history: {} is damaged; left alone",
                file.display()
            );
            Loaded::Damaged
        }
    }
}

/// Where an unreadable history file is kept when the first new pick is written.
fn bad_name(file: &Path) -> PathBuf {
    file.with_extension("json.bad")
}

/// Deletes `file`; a file that is not there is fine, anything else is one `warn` line.
fn remove(file: &Path) {
    if let Err(e) = std::fs::remove_file(file) {
        if e.kind() != std::io::ErrorKind::NotFound {
            log::warn!("launcher history: cannot delete {}: {e}", file.display());
        }
    }
}

/// The history in memory and its file.
pub(super) struct History {
    /// `None` when `LOCALAPPDATA` is not set: nothing is read or written.
    file: Option<PathBuf>,
    usage: Usage,
    /// `launcher.history` (and the launcher is on).
    on: bool,
    /// The file was left alone because it could not be read; the first write keeps it as `.bad`.
    damaged: bool,
    /// A pick is not written yet; the instant it is due.
    due: Option<Instant>,
}

impl History {
    pub(super) fn new(file: Option<PathBuf>) -> Self {
        Self {
            file,
            usage: Usage::default(),
            on: false,
            damaged: false,
            due: None,
        }
    }

    /// Applies `launcher.enabled` and `launcher.history`. The setting off clears the memory and deletes the file (also
    /// when it was never on in this run). On with the launcher on reads the file once. On with the launcher off frees
    /// the memory and keeps the file.
    pub(super) fn apply(&mut self, enabled: bool, history: bool) {
        if history && enabled {
            if !self.on {
                self.load();
            }
            self.on = true;
            return;
        }
        if history {
            self.flush();
            self.on = false;
            self.usage = Usage::default();
            return;
        }
        self.on = false;
        self.usage.clear();
        self.damaged = false;
        self.due = None;
        if let Some(file) = &self.file {
            // The `.bad` copy of an unreadable file is history too: it goes with the file.
            remove(file);
            remove(&bad_name(file));
        }
    }

    fn load(&mut self) {
        self.usage = Usage::default();
        self.damaged = false;
        let Some(file) = &self.file else {
            return;
        };
        match read_file(file) {
            Loaded::Usage(usage) => self.usage = usage,
            Loaded::Damaged => self.damaged = true,
            Loaded::Missing => {}
        }
    }

    pub(super) fn usage(&self) -> &Usage {
        &self.usage
    }

    /// Records a pick of `key` for the folded `query` on `day`. Nothing while the history is off, and nothing for a
    /// key that is not an app, a Settings page or a Control Panel item. The write is due `5 s` after the last pick.
    pub(super) fn record(&mut self, query: &str, key: &str, day: u32, now: Instant) {
        if !self.on || !RECORDED.iter().any(|p| key.starts_with(p)) {
            return;
        }
        self.usage.record(query, key, day);
        self.due = Some(now + WRITE_DELAY);
    }

    /// Records a command line that started (§3.2.2): oldest first, at most 50, written with the picks. Nothing while the
    /// history is off. The line is never logged: it may hold a secret.
    pub(super) fn record_run(&mut self, line: &str, now: Instant) {
        if self.on && self.usage.record_run(line) {
            self.due = Some(now + WRITE_DELAY);
        }
    }

    /// Drops a line from the run history ("Remove from history").
    pub(super) fn forget_run(&mut self, line: &str, now: Instant) {
        if self.on && self.usage.forget_run(line) {
            self.due = Some(now + WRITE_DELAY);
        }
    }

    /// The panel closed: a pick that waits is due now.
    pub(super) fn close(&mut self, now: Instant) {
        if self.due.is_some() {
            self.due = Some(now);
        }
    }

    /// When the app's deadline timer must call [`History::write_if_due`].
    pub(super) fn deadline(&self) -> Option<Instant> {
        self.due
    }

    /// Writes the file when a pick is due at `now`.
    pub(super) fn write_if_due(&mut self, now: Instant) {
        if self.due.is_some_and(|due| due <= now) {
            self.write();
        }
    }

    /// Writes a pick that still waits (the shell is ending).
    pub(super) fn flush(&mut self) {
        if self.due.is_some() {
            self.write();
        }
    }

    fn write(&mut self) {
        self.due = None;
        let Some(file) = &self.file else {
            return;
        };
        if self.damaged {
            let kept = bad_name(file);
            if let Err(e) = std::fs::rename(file, &kept) {
                // Writing now would destroy the only copy: the file stays damaged and the next pick tries again.
                log::warn!(
                    "launcher history: cannot keep the unreadable file, nothing written: {e}"
                );
                return;
            }
            log::info!(
                "launcher history: the unreadable file is kept as {}",
                kept.display()
            );
            self.damaged = false;
        }
        if let Err(e) = dbb_config::atomic_write(file, &self.usage.to_json()) {
            log::warn!("launcher history: write failed: {e}");
        }
    }
}

#[cfg(test)]
mod tests;

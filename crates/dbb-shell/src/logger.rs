//! A small file logger for the UI: `%LOCALAPPDATA%\desktop-but-better\logs\dbb-shell.log`, next to the guard's
//! `dbb.log`. A log over 1 MB is renamed to `dbb-shell.log.old` when the UI starts and again whenever a run writes that
//! much (the count is of the bytes this process wrote, so a long run keeps at most about 2 MB). Debug builds also write
//! to stderr.
//! The level comes from `DBB_LOG` (default `info`). Lines are flushed on `info` and above and at exit.

use std::fs::{self, File, OpenOptions};
use std::io::{BufWriter, Write};
use std::path::PathBuf;
use std::str::FromStr;
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

use log::{LevelFilter, Log, Metadata, Record};

const MAX_BYTES: u64 = 1024 * 1024;

/// The open log file and how much it holds.
struct Sink {
    out: BufWriter<File>,
    path: PathBuf,
    /// Bytes in the file: what it held when it was opened, plus what this process wrote.
    bytes: u64,
}

struct Logger {
    out: Mutex<Option<Sink>>,
    start: OnceLock<Instant>,
}

static LOGGER: Logger = Logger {
    out: Mutex::new(None),
    start: OnceLock::new(),
};

/// Whether `incoming` more bytes must go to a fresh file: the file holds `bytes` and would pass [`MAX_BYTES`]. A file
/// that holds nothing is never rotated (a line longer than the limit still gets written).
fn rotates(bytes: u64, incoming: usize) -> bool {
    bytes > 0 && bytes + incoming as u64 > MAX_BYTES
}

/// Opens the log (appending), after renaming one that is already over the limit to `dbb-shell.log.old`.
fn open() -> Option<Sink> {
    let path = PathBuf::from(std::env::var_os("LOCALAPPDATA")?)
        .join("desktop-but-better")
        .join("logs")
        .join("dbb-shell.log");
    fs::create_dir_all(path.parent()?).ok()?;
    if fs::metadata(&path).is_ok_and(|m| m.len() >= MAX_BYTES) {
        let _ = fs::rename(&path, path.with_extension("log.old"));
    }
    let bytes = fs::metadata(&path).map_or(0, |m| m.len());
    let file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .ok()?;
    Some(Sink {
        out: BufWriter::new(file),
        path,
        bytes,
    })
}

impl Sink {
    /// Writes a line; first moves the file aside when the line would take it over the limit (the old one is replaced).
    fn write(&mut self, line: &str, flush: bool) {
        if rotates(self.bytes, line.len()) {
            self.rotate();
        }
        if self.out.write_all(line.as_bytes()).is_ok() {
            self.bytes += line.len() as u64;
        }
        if flush {
            let _ = self.out.flush();
        }
    }

    /// Starts a new file: the full one is renamed to `dbb-shell.log.old`. When the rename fails (the `.old` file is open
    /// in an editor, say) the log is emptied instead, with one line that says so: reopened in place it would grow without
    /// limit, as the count starts again.
    fn rotate(&mut self) {
        let _ = self.out.flush();
        let renamed = fs::rename(&self.path, self.path.with_extension("log.old"));
        let mut open = OpenOptions::new();
        open.create(true);
        if renamed.is_ok() {
            open.append(true);
        } else {
            open.write(true).truncate(true);
        }
        // No new file (the folder is gone): the old writer goes on, and the count starts again.
        if let Ok(file) = open.open(&self.path) {
            self.out = BufWriter::new(file);
        }
        self.bytes = 0;
        if let Err(e) = renamed {
            let note = format!("log: cannot move the full log aside ({e}); it was emptied\n");
            if self.out.write_all(note.as_bytes()).is_ok() {
                self.bytes += note.len() as u64;
            }
        }
    }
}

/// Lines at `info` and above reach the file at once: the guard stops a UI by killing it and a crash (0xc0000005) never
/// reaches the exit flush, and a buffered `info` tail is the part of the log that says what happened (the fullscreen and
/// tray lines of a two-minute game session were lost that way). `debug` and `trace` stay buffered: they come in bursts.
fn flushes(level: log::Level) -> bool {
    level <= log::Level::Info
}

impl Log for Logger {
    fn enabled(&self, metadata: &Metadata) -> bool {
        // wgpu and naga log tens of thousands of debug lines per shader; only their warnings and errors matter.
        let noisy = metadata.target().starts_with("wgpu") || metadata.target().starts_with("naga");
        metadata.level() <= log::max_level() && (!noisy || metadata.level() <= log::Level::Warn)
    }

    fn log(&self, record: &Record) {
        if !self.enabled(record.metadata()) {
            return;
        }
        let t = self.start.get_or_init(Instant::now).elapsed();
        let line = format!(
            "+{:>4}.{:03} {:<5} {}\n",
            t.as_secs(),
            t.subsec_millis(),
            record.level(),
            record.args()
        );
        #[cfg(debug_assertions)]
        eprint!("{line}");
        if let Ok(mut guard) = self.out.lock() {
            if let Some(sink) = guard.as_mut() {
                sink.write(&line, flushes(record.level()));
            }
        }
    }

    fn flush(&self) {
        if let Ok(mut guard) = self.out.lock() {
            if let Some(sink) = guard.as_mut() {
                let _ = sink.out.flush();
            }
        }
    }
}

pub fn init() {
    let _ = LOGGER.start.set(Instant::now());
    if let Ok(mut guard) = LOGGER.out.lock() {
        *guard = open();
    }
    let level = std::env::var("DBB_LOG")
        .ok()
        .and_then(|v| LevelFilter::from_str(v.trim()).ok())
        .unwrap_or(LevelFilter::Info);
    if log::set_logger(&LOGGER).is_ok() {
        log::set_max_level(level);
    }
}

/// Flush buffered lines; call before exit.
pub fn flush() {
    log::logger().flush();
}

#[cfg(test)]
mod tests;

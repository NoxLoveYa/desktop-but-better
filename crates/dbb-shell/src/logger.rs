//! A small file logger for the UI: `%LOCALAPPDATA%\desktop-but-better\logs\dbb-shell.log`, next to the guard's
//! `dbb.log`. A log over 1 MB is renamed to `dbb-shell.log.old` when the UI starts. Debug builds also write to stderr.
//! The level comes from `DBB_LOG` (default `info`). Lines are flushed on `info` and above and at exit.

use std::fs::{self, File, OpenOptions};
use std::io::{BufWriter, Write};
use std::str::FromStr;
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

use log::{LevelFilter, Log, Metadata, Record};

const MAX_BYTES: u64 = 1024 * 1024;

struct Logger {
    out: Mutex<Option<BufWriter<File>>>,
    start: OnceLock<Instant>,
}

static LOGGER: Logger = Logger {
    out: Mutex::new(None),
    start: OnceLock::new(),
};

fn open() -> Option<File> {
    let path = std::path::PathBuf::from(std::env::var_os("LOCALAPPDATA")?)
        .join("desktop-but-better")
        .join("logs")
        .join("dbb-shell.log");
    fs::create_dir_all(path.parent()?).ok()?;
    if fs::metadata(&path).is_ok_and(|m| m.len() >= MAX_BYTES) {
        let _ = fs::rename(&path, path.with_extension("log.old"));
    }
    OpenOptions::new().create(true).append(true).open(path).ok()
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
            if let Some(out) = guard.as_mut() {
                let _ = out.write_all(line.as_bytes());
                if flushes(record.level()) {
                    let _ = out.flush();
                }
            }
        }
    }

    fn flush(&self) {
        if let Ok(mut guard) = self.out.lock() {
            if let Some(out) = guard.as_mut() {
                let _ = out.flush();
            }
        }
    }
}

pub fn init() {
    let _ = LOGGER.start.set(Instant::now());
    if let Ok(mut guard) = LOGGER.out.lock() {
        *guard = open().map(BufWriter::new);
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
mod tests {
    use super::*;

    #[test]
    fn info_and_above_are_flushed_debug_and_trace_are_not() {
        assert!(
            flushes(log::Level::Error) && flushes(log::Level::Warn) && flushes(log::Level::Info)
        );
        assert!(!flushes(log::Level::Debug) && !flushes(log::Level::Trace));
    }
}

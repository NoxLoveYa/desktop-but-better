//! Minimal file logger (docs/taskbar-hide-restore.md 9.4).
//!
//! Appends to `%LOCALAPPDATA%\desktop-but-better\logs\dbb.log`. At 1 MB the file is renamed to `dbb.log.old` and a new
//! one starts. Writes are buffered and flushed on `warn` and above and at exit ([`flush`]). Debug builds also write to
//! stderr. The level comes from `DBB_LOG` (default `info`).

use log::{LevelFilter, Log, Metadata, Record};
use std::fs::{self, File, OpenOptions};
use std::io::{BufWriter, Write};
use std::path::PathBuf;
use std::str::FromStr;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

const MAX_BYTES: u64 = 1024 * 1024;

struct Sink {
    path: PathBuf,
    out: BufWriter<File>,
    written: u64,
}

struct Logger {
    sink: Mutex<Option<Sink>>,
}

static LOGGER: Logger = Logger {
    sink: Mutex::new(None),
};

/// `%LOCALAPPDATA%\desktop-but-better\logs\dbb.log`, or `None` when `LOCALAPPDATA` is not set.
fn log_path() -> Option<PathBuf> {
    let base = std::env::var_os("LOCALAPPDATA")?;
    Some(
        PathBuf::from(base)
            .join("desktop-but-better")
            .join("logs")
            .join("dbb.log"),
    )
}

fn open(path: &PathBuf) -> std::io::Result<Sink> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let file = OpenOptions::new().create(true).append(true).open(path)?;
    let written = file.metadata().map(|m| m.len()).unwrap_or(0);
    Ok(Sink {
        path: path.clone(),
        out: BufWriter::new(file),
        written,
    })
}

/// Rename the full log to `dbb.log.old` (replacing an older one) and start a new file.
fn rotate(sink: &mut Sink) -> std::io::Result<()> {
    sink.out.flush()?;
    let old = sink.path.with_extension("log.old");
    // The open handle is replaced below; rename first so the new file starts empty. Windows allows renaming a file
    // opened by std (it opens with FILE_SHARE_DELETE).
    fs::rename(&sink.path, old)?;
    *sink = open(&sink.path.clone())?;
    Ok(())
}

/// Level from the `DBB_LOG` value; unknown or missing means `info`.
fn parse_level(value: Option<&str>) -> LevelFilter {
    value
        .and_then(|v| LevelFilter::from_str(v.trim()).ok())
        .unwrap_or(LevelFilter::Info)
}

/// `YYYY-MM-DD HH:MM:SS.mmm` in UTC. No time crate: civil date from days since the epoch.
fn timestamp(now: SystemTime) -> String {
    let d = now.duration_since(UNIX_EPOCH).unwrap_or_default();
    let secs = d.as_secs();
    let (days, rem) = (secs / 86_400, secs % 86_400);
    // Days to civil date (Howard Hinnant's algorithm, public domain).
    let z = days as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02}:{:02}.{:03}",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60,
        d.subsec_millis()
    )
}

impl Log for Logger {
    fn enabled(&self, metadata: &Metadata) -> bool {
        metadata.level() <= log::max_level()
    }

    fn log(&self, record: &Record) {
        if !self.enabled(record.metadata()) {
            return;
        }
        let line = format!(
            "{} {:<5} {}\n",
            timestamp(SystemTime::now()),
            record.level(),
            record.args()
        );
        #[cfg(debug_assertions)]
        eprint!("{line}");
        let Some(mut guard) = self.lock() else { return };
        let Some(sink) = guard.as_mut() else { return };
        if sink.written >= MAX_BYTES && rotate(sink).is_err() {
            // Cannot rotate: keep appending rather than lose lines.
            sink.written = 0;
        }
        if sink.out.write_all(line.as_bytes()).is_ok() {
            sink.written += line.len() as u64;
        }
        if record.level() <= log::Level::Warn {
            let _ = sink.out.flush();
        }
    }

    fn flush(&self) {
        if let Some(mut guard) = self.lock() {
            if let Some(sink) = guard.as_mut() {
                let _ = sink.out.flush();
            }
        }
    }
}

impl Logger {
    /// The sink lock. Inside a panic hook (the thread is panicking) it never blocks: if the panic came from code that
    /// holds this lock, waiting for it would hang the process before the restore (6.5 "never takes locks").
    fn lock(&self) -> Option<std::sync::MutexGuard<'_, Option<Sink>>> {
        if std::thread::panicking() {
            self.sink.try_lock().ok()
        } else {
            self.sink.lock().ok()
        }
    }
}

/// Install the logger. A log file that cannot be opened is not fatal: logging then goes to stderr in debug builds
/// and nowhere in release builds.
pub fn init() {
    if let Some(path) = log_path() {
        if let Ok(sink) = open(&path) {
            if let Ok(mut guard) = LOGGER.sink.lock() {
                *guard = Some(sink);
            }
        }
    }
    let level = parse_level(std::env::var("DBB_LOG").ok().as_deref());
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
    use std::time::Duration;

    #[test]
    fn level_from_env_value() {
        assert_eq!(parse_level(None), LevelFilter::Info);
        assert_eq!(parse_level(Some("debug")), LevelFilter::Debug);
        assert_eq!(parse_level(Some(" WARN ")), LevelFilter::Warn);
        assert_eq!(parse_level(Some("nonsense")), LevelFilter::Info);
    }

    #[test]
    fn timestamp_known_instants() {
        assert_eq!(timestamp(UNIX_EPOCH), "1970-01-01 00:00:00.000");
        // 2000-03-01 00:00:00 UTC (just after a leap day), 2026-12-04 13:45:56.789 UTC.
        assert_eq!(
            timestamp(UNIX_EPOCH + Duration::from_secs(951_868_800)),
            "2000-03-01 00:00:00.000"
        );
        assert_eq!(
            timestamp(UNIX_EPOCH + Duration::from_millis(1_796_391_956_789)),
            "2026-12-04 13:45:56.789"
        );
    }

    #[test]
    fn rotation_moves_log_to_old() {
        let dir = std::env::temp_dir().join(format!("dbb-logger-test-{}", std::process::id()));
        let path = dir.join("dbb.log");
        let mut sink = open(&path).unwrap();
        sink.out.write_all(b"first\n").unwrap();
        rotate(&mut sink).unwrap();
        sink.out.write_all(b"second\n").unwrap();
        sink.out.flush().unwrap();
        assert_eq!(
            fs::read_to_string(dir.join("dbb.log.old")).unwrap(),
            "first\n"
        );
        assert_eq!(fs::read_to_string(&path).unwrap(), "second\n");
        // A second rotation replaces the older .old file.
        rotate(&mut sink).unwrap();
        assert_eq!(
            fs::read_to_string(dir.join("dbb.log.old")).unwrap(),
            "second\n"
        );
        drop(sink);
        let _ = fs::remove_dir_all(&dir);
    }
}

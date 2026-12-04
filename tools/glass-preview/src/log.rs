//! Logging that cannot fail, and the record of why the process ended.
//!
//! `println!` / `eprintln!` panic when the stream is gone (a closed pipe, a console that was
//! closed): the panic ended the tool without a word. Everything goes through `outln!` /
//! `errln!` instead, which ignore write errors. A panic hook appends the panic to
//! `out/panic.log`, and every way out of the program records its reason with [`exit_reason`]
//! (stderr and `out/exit.log`), so a silent exit leaves a trace even when both streams are
//! closed.

use std::{
    fmt,
    fs::OpenOptions,
    io::Write,
    panic::PanicHookInfo,
    path::{Path, PathBuf},
};

use crate::settings;

/// Writes one line to stdout; a write error (closed pipe) is ignored.
pub fn stdout_line(args: fmt::Arguments) {
    let mut out = std::io::stdout().lock();
    let _ = out.write_fmt(args);
    let _ = out.write_all(b"\n");
}

/// Writes one line to stderr; a write error is ignored.
pub fn stderr_line(args: fmt::Arguments) {
    let mut err = std::io::stderr().lock();
    let _ = err.write_fmt(args);
    let _ = err.write_all(b"\n");
}

/// `println!` that never panics.
macro_rules! outln {
    ($($arg:tt)*) => { $crate::log::stdout_line(format_args!($($arg)*)) };
}

/// `eprintln!` that never panics.
macro_rules! errln {
    ($($arg:tt)*) => { $crate::log::stderr_line(format_args!($($arg)*)) };
}

pub fn panic_log_path() -> PathBuf {
    settings::out_dir().join("panic.log")
}

pub fn exit_log_path() -> PathBuf {
    settings::out_dir().join("exit.log")
}

/// Appends `text` (and a newline) to `path`, creating the folder. Errors are ignored: the log
/// must never be the thing that fails.
fn append(path: &Path, text: &str) {
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(file, "{text}");
    }
}

/// What the panic hook writes: thread, location, message, backtrace.
fn panic_text(info: &PanicHookInfo<'_>) -> String {
    let thread = std::thread::current();
    let message = info
        .payload()
        .downcast_ref::<&str>()
        .map(|s| (*s).to_string())
        .or_else(|| info.payload().downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "(no message)".into());
    let at = info
        .location()
        .map_or("unknown location".to_string(), |l| l.to_string());
    format!(
        "[{}] panic in thread '{}' at {at}: {message}\n{}",
        crate::utc_stamp(),
        thread.name().unwrap_or("unnamed"),
        std::backtrace::Backtrace::force_capture()
    )
}

/// Installs the panic hook: the panic goes to `out/panic.log` and to stderr (where possible)
/// before the default unwinding goes on.
pub fn install_panic_hook() {
    std::panic::set_hook(Box::new(|info| {
        let text = panic_text(info);
        append(&panic_log_path(), &text);
        stderr_line(format_args!("{text}"));
    }));
}

/// Records why the process is ending: one line on stderr and one in `out/exit.log`. Call it on
/// every path out of the program.
pub fn exit_reason(reason: &str) {
    let line = format!("[{}] exit: {reason}", crate::utc_stamp());
    stderr_line(format_args!("{line}"));
    append(&exit_log_path(), &line);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn append_creates_the_folder_and_adds_lines() {
        let dir = std::env::temp_dir().join(format!("glass-preview-log-{}", std::process::id()));
        let file = dir.join("nested").join("x.log");
        append(&file, "one");
        append(&file, "two");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "one\ntwo\n");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn logging_to_a_broken_path_does_not_panic() {
        // A file where a folder should be: create_dir_all fails, the write fails, nothing panics.
        let dir =
            std::env::temp_dir().join(format!("glass-preview-log-bad-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let blocker = dir.join("file");
        std::fs::write(&blocker, "x").unwrap();
        append(&blocker.join("sub").join("y.log"), "lost");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn line_helpers_do_not_panic() {
        stdout_line(format_args!("stdout {}", 1));
        stderr_line(format_args!("stderr {}", 2));
    }
}

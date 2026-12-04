//! Phase 1 guard: hide the Windows taskbar and always put it back.
//!
//! Spec: `docs/taskbar-hide-restore.md`. `policy`, `state` and `sweep` hold the logic and compile on any OS; only
//! `os::windows` uses `unsafe` and the `windows` crate (9.1).

pub mod events;
pub mod os;
pub mod policy;
pub mod reactor;
pub mod state;
pub mod sweep;

use std::fmt;

/// One OS-agnostic error type (9.4).
#[derive(Debug)]
pub enum Error {
    /// A failed OS call: the HRESULT or Win32 code and the name of the call.
    Os { code: i32, op: &'static str },
    Io(std::io::Error),
    StateFile(String),
    /// A restore could not finish (no taskbar yet, explorer hung, app-bar write failed). The state file is kept, so
    /// running `dbb --restore` again is safe.
    Incomplete(&'static str),
    /// `dbb --quit` found no running instance (no hidden window of the guard's class).
    NotRunning,
    /// Stub marker for build steps that are not done yet (docs/taskbar-hide-restore.md section 11). Remove when the
    /// last stub is gone.
    NotImplemented(&'static str),
}

pub type Result<T> = std::result::Result<T, Error>;

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Os { code, op } => write!(f, "{op} failed: {code:#010x}"),
            Error::Io(e) => write!(f, "I/O error: {e}"),
            Error::StateFile(s) => write!(f, "state file: {s}"),
            Error::Incomplete(s) => write!(f, "restore incomplete: {s}"),
            Error::NotRunning => write!(f, "no running dbb instance"),
            Error::NotImplemented(what) => write!(f, "not implemented: {what}"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::Io(e) => Some(e),
            _ => None,
        }
    }
}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error::Io(e)
    }
}

/// Timings (5.5, 5.6). The state file and log paths come from `%LOCALAPPDATA%`.
#[derive(Debug, Clone, Default)]
pub struct Config {
    pub timings: policy::Timings,
}

/// What `restore_from_state_file` did (6.1, 6.6).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RestoreOutcome {
    /// A single-instance mutex exists: that instance owns the state; nothing was touched (6.6 step 1).
    InstanceRunning,
    /// No state file and no hidden taskbar: nothing to do.
    NothingToRestore,
    /// No (usable) state file: `shown` hidden taskbars were shown; the auto-hide setting was left alone (6.6 step 3).
    ShownOnly { shown: usize },
    /// The state file was applied: auto-hide is `autohide` (restore rule), `shown` hidden taskbars were shown, the
    /// file is deleted.
    Restored { autohide: bool, shown: usize },
}

/// Owns the guard thread started by [`spawn`].
#[derive(Debug)]
pub struct GuardHandle {}

impl GuardHandle {
    /// Posts `WM_CLOSE` to the guard thread, joins it; the guard restores on the way out.
    pub fn stop(self) -> Result<()> {
        Err(Error::NotImplemented("GuardHandle::stop"))
    }
}

/// Phase 1 `dbb` main: hide and keep hidden until `WM_CLOSE` (`dbb --quit`), then restore and return. Runs the message
/// loop of 5.4 on the calling thread, which must not run another loop. Returns `Err` when the guard could not start
/// (nothing was changed) or the restore on the way out was incomplete (the state file stays; `dbb --restore` fixes it).
///
/// Not yet (build step 7): single-instance mutex, build floor refusal, watchdog, console handler, panic hook and
/// logoff handling.
pub fn run_on_current_thread(cfg: Config) -> Result<()> {
    #[cfg(windows)]
    {
        os::windows::run::run(cfg)
    }
    #[cfg(not(windows))]
    {
        let _ = cfg;
        Err(Error::NotImplemented("run (Windows only)"))
    }
}

/// `dbb --quit`: post `WM_CLOSE` to the running instance's hidden window (7). `Err(Error::NotRunning)` when there is
/// none. Does not wait for the restore.
pub fn request_quit() -> Result<()> {
    #[cfg(windows)]
    {
        os::windows::run::request_quit()
    }
    #[cfg(not(windows))]
    {
        Err(Error::NotImplemented("--quit (Windows only)"))
    }
}

/// Runs the guard on its own thread with its own message loop (phase 2 seam, 9.5).
pub fn spawn(_cfg: Config) -> Result<GuardHandle> {
    Err(Error::NotImplemented("spawn (build steps 5 to 7)"))
}

/// `--restore` and the watchdog: put back the original auto-hide value and show the taskbars (6.6, 5.8).
///
/// Not yet: when there is no taskbar, 6.6 step 2 waits up to 30 s for one with the hook (build step 7). For now that
/// case is `Err(Error::Incomplete)` with the state file kept.
pub fn restore_from_state_file() -> Result<RestoreOutcome> {
    #[cfg(windows)]
    {
        if os::instance_running() {
            return Ok(RestoreOutcome::InstanceRunning);
        }
        let store = sweep::FileStore::default_location().ok_or_else(|| Error::StateFile("LOCALAPPDATA is not set".into()))?;
        sweep::restore_from_store(&mut os::windows::WinShell::new(), &store)
    }
    #[cfg(not(windows))]
    {
        Err(Error::NotImplemented("restore (Windows only)"))
    }
}

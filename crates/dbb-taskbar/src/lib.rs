//! Phase 1 guard: hide the Windows taskbar and always put it back.
//!
//! Spec: `docs/taskbar-hide-restore.md`. `policy`, `state` and `sweep` hold the logic and compile on any OS; only
//! `os::windows` uses `unsafe` and the `windows` crate (9.1).

pub mod os;
pub mod policy;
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

/// Timings (5.5, 5.6) and paths. Filled in by later steps.
#[derive(Debug, Clone, Default)]
pub struct Config {}

/// What `restore_from_state_file` did (6.1, 6.6). Variants are filled in by step 5.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RestoreOutcome {
    /// No state file: nothing to restore.
    NothingToRestore,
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

/// Phase 1 `dbb` main: hide and keep hidden until asked to quit.
pub fn run_on_current_thread(_cfg: Config) -> Result<()> {
    Err(Error::NotImplemented("run (build steps 5 to 7)"))
}

/// Runs the guard on its own thread with its own message loop (phase 2 seam, 9.5).
pub fn spawn(_cfg: Config) -> Result<GuardHandle> {
    Err(Error::NotImplemented("spawn (build steps 5 to 7)"))
}

/// `--restore` and the watchdog: put back the original auto-hide value and show the taskbars.
pub fn restore_from_state_file() -> Result<RestoreOutcome> {
    log::debug!("restore_from_state_file: stub");
    Err(Error::NotImplemented("restore (build step 5)"))
}

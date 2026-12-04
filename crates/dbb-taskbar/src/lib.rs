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
    /// A restore could not finish (no taskbar yet, explorer hung, app-bar write failed). The state file is kept, so
    /// running `dbb --restore` again is safe.
    Incomplete(&'static str),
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

/// Phase 1 `dbb` main: hide and keep hidden until asked to quit.
pub fn run_on_current_thread(_cfg: Config) -> Result<()> {
    Err(Error::NotImplemented("run (build steps 5 to 7)"))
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

/// TEMPORARY dev flag for build step 5 (debug builds, `dbb --dev-sweep-once`): write the state file, run one hide
/// sweep, wait for the first settle delay, confirm the auto-hide write and sweep once more, then exit **leaving the
/// taskbar hidden**. `dbb --restore` puts it back. Remove with step 6. Returns the lines to print.
#[cfg(debug_assertions)]
pub fn dev_sweep_once() -> Result<Vec<String>> {
    #[cfg(windows)]
    {
        use sweep::{Guard, Identity, Started};
        let pid = std::process::id();
        let created = os::process_created(pid).ok_or(Error::Os { code: 0, op: "GetProcessTimes (own process)" })?;
        let store = sweep::FileStore::default_location().ok_or_else(|| Error::StateFile("LOCALAPPDATA is not set".into()))?;
        let timings = policy::Timings::default();
        let mut guard = match Guard::start(os::windows::WinShell::new(), store, timings, Identity { pid, created }, os::process_created)? {
            Started::Guard(g) => g,
            Started::AnotherInstance => return Err(Error::Incomplete("another instance runs (state file names a live process)")),
            Started::NoTaskbar => return Err(Error::Incomplete("no taskbar found")),
        };
        let mut out = vec![format!("state file written; restore_autohide = {}", guard.restore_autohide())];
        let first = guard.hide_sweep(os::now_ms());
        out.push(format!("sweep 1: {first:?}"));
        if let Some(ms) = first.settle_ms {
            // Dev only. The real guard arms a timer (step 6); here we wait so explorer's re-show (a reaction to the
            // auto-hide change) lands before the second sweep.
            std::thread::sleep(std::time::Duration::from_millis(ms));
            if guard.confirm_pending() {
                let obs = guard.check_autohide(os::now_ms())?;
                out.push(format!("confirm check: {obs:?}"));
            }
            let second = guard.hide_sweep(os::now_ms());
            out.push(format!("sweep 2: {second:?}"));
        }
        Ok(out)
    }
    #[cfg(not(windows))]
    {
        Err(Error::NotImplemented("--dev-sweep-once (Windows only)"))
    }
}

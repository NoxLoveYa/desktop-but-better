//! Phase 1 guard: hide the Windows taskbar and always put it back.
//!
//! Spec: `docs/taskbar-hide-restore.md`. `policy`, `state` and `sweep` hold the logic and compile on any OS; only
//! `os::windows` uses `unsafe` and the `windows` crate (9.1).

pub mod autostart;
pub mod events;
pub mod guarantees;
pub mod os;
pub mod policy;
pub mod reactor;
pub mod reveal;
pub mod state;
pub mod supervise;
pub mod sweep;

use std::fmt;

/// One OS-agnostic error type (9.4).
#[derive(Debug)]
pub enum Error {
    /// A failed OS call: the HRESULT or Win32 code and the name of the call.
    Os {
        code: i32,
        op: &'static str,
    },
    Io(std::io::Error),
    StateFile(String),
    /// A restore could not finish (no taskbar yet, explorer hung, app-bar write failed). The state file is kept, so
    /// running `dbb --restore` again is safe.
    Incomplete(&'static str),
    /// `dbb --quit` found no running instance (no hidden window of the guard's class).
    NotRunning,
    /// A second plain `dbb` start: the single-instance mutex exists (7). Nothing was changed.
    AlreadyRunning,
    /// Start-up refusal below the build floor (10, 14). Nothing was changed.
    BelowFloor {
        build: u32,
    },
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
            Error::AlreadyRunning => write!(f, "dbb is already running (dbb --quit stops it)"),
            Error::BelowFloor { build } => write!(
                f,
                "Windows build {build} is below the supported floor {}; nothing was changed (dbb --restore still works)",
                state::MIN_BUILD
            ),
            Error::NotImplemented(what) => write!(f, "not implemented: {what}"),
        }
    }
}

impl Error {
    /// Process exit code of `dbb`: 2 below the build floor (10), 1 for every other failure.
    pub fn exit_code(&self) -> u8 {
        match self {
            Error::BelowFloor { .. } => 2,
            _ => 1,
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
    /// `dbb --no-shell`: phase 1 behaviour only, the guard does not start `dbb-shell.exe` (docs/shell-design.md 3.5).
    pub no_shell: bool,
    /// `dbb --debug-panic` / `--debug-crash` (10): debug builds only.
    #[cfg(debug_assertions)]
    pub debug_fault: Option<DebugFault>,
}

/// A deliberate fault 5 s after the guard started, for QA of the restore guarantees (10).
#[cfg(debug_assertions)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DebugFault {
    /// `panic!` on the loop thread (inside the window procedure, which aborts after the hook).
    Panic,
    /// A write through a null pointer: an access violation, no code runs in the process.
    Crash,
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

/// Phase 1 `dbb` main: hide and keep hidden until `WM_CLOSE` (`dbb --quit`, a console control event or the end of the
/// session), then restore and return. Runs the message loop of 5.4 on the calling thread, which must not run another
/// loop. Returns `Err` when the guard could not start (nothing was changed: below the build floor, another instance, no
/// state file location) or the restore on the way out was incomplete (the state file stays; `dbb --restore` fixes it).
///
/// Also installs the console control handler and starts the watchdog (6.4, 6.5). The panic hook belongs to the binary,
/// which calls [`restore_on_panic`] from it.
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

/// `dbb --autostart on|off`: write or delete the HKCU `Run` value `desktop-but-better` (docs/shell-design.md 3.5).
/// Only the guard binary writes the registry; the UI calls `dbb.exe --autostart`.
pub fn set_autostart(on: bool) -> Result<()> {
    #[cfg(windows)]
    {
        os::windows::autostart::set(on)
    }
    #[cfg(not(windows))]
    {
        let _ = on;
        Err(Error::NotImplemented("--autostart (Windows only)"))
    }
}

/// Runs the guard on its own thread with its own message loop (phase 2 seam, 9.5).
pub fn spawn(_cfg: Config) -> Result<GuardHandle> {
    Err(Error::NotImplemented("spawn (build steps 5 to 7)"))
}

/// `--restore`: put back the original auto-hide value and show the taskbars (6.6). When a state file exists but explorer
/// has no taskbar yet, waits up to 30 s for one (global show hook plus `TaskbarCreated`: an event wait, not a poll).
/// Works on any Windows build (14).
pub fn restore_from_state_file() -> Result<RestoreOutcome> {
    #[cfg(windows)]
    {
        if os::instance_running() {
            return Ok(RestoreOutcome::InstanceRunning);
        }
        let store = sweep::FileStore::default_location()
            .ok_or_else(|| Error::StateFile("LOCALAPPDATA is not set".into()))?;
        let mut waiter = os::windows::wait::Waiter::default();
        sweep::restore_with_wait(
            &mut os::windows::WinShell::new(),
            &store,
            guarantees::RESTORE_WAIT_MS,
            os::now_ms,
            |ms| waiter.wait(ms),
        )
    }
    #[cfg(not(windows))]
    {
        Err(Error::NotImplemented("restore (Windows only)"))
    }
}

/// `dbb --watchdog <h>` (internal, 6.4): sleep until the process behind the inherited handle `h` ends, then restore
/// from the state file if it is that process's. Returns what it did.
pub fn run_watchdog(handle: &str) -> Result<sweep::WatchdogOutcome> {
    #[cfg(windows)]
    {
        let parent = os::windows::proc::wait_for_parent(handle)?;
        let store = sweep::FileStore::default_location()
            .ok_or_else(|| Error::StateFile("LOCALAPPDATA is not set".into()))?;
        let mut waiter = os::windows::wait::Waiter::default();
        sweep::watchdog_restore(
            &mut os::windows::WinShell::new(),
            &store,
            parent,
            guarantees::RESTORE_WAIT_MS,
            os::now_ms,
            |ms| waiter.wait(ms),
        )
    }
    #[cfg(not(windows))]
    {
        let _ = handle;
        Err(Error::NotImplemented("watchdog (Windows only)"))
    }
}

/// Called by the binary's panic hook (6.5), after it logged and flushed. When the watchdog is alive it will restore
/// once the process aborts, so this does nothing. Otherwise it restores in-process with the value held in the atomics
/// and a fresh enumeration (best effort, no locks of ours). Does nothing before the guard has written its state file.
pub fn restore_on_panic() {
    #[cfg(windows)]
    os::windows::session::emergency_restore("panic");
}

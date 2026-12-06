//! Glue: runs a hide sweep (5.2), an auto-hide check (6.7) or a restore (5.8) through the [`crate::os::Shell`] trait
//! and `policy` (docs/taskbar-hide-restore.md). Build step 5. Compiles and tests on any OS with a `FakeShell`.
//!
//! The caller (step 6: the message loop) owns the clock and the timers. Methods take `now` (milliseconds) and return
//! the delays to arm.

mod guard;
mod restore;

use crate::os::Shell;
use crate::policy::{AutohideTracker, BackoffEntry, Policy, ReassertTimer};
use crate::state::{self, StateFile};
use crate::Result;
use std::io::Write;
use std::path::PathBuf;

/// Where the state file lives (6.1). A trait so tests can watch the order of writes against the shell calls.
pub trait StateStore {
    /// `None` when the file does not exist.
    fn read(&self) -> Result<Option<String>>;
    /// Atomic: the old content or the new one is always there.
    fn write(&self, s: &StateFile) -> Result<()>;
    /// Not an error when the file is already gone.
    fn delete(&self) -> Result<()>;
}

/// The state file on disk: `%LOCALAPPDATA%\desktop-but-better\taskbar-state.txt` (6.1).
#[derive(Debug, Clone)]
pub struct FileStore {
    path: PathBuf,
}

impl FileStore {
    pub fn new(path: PathBuf) -> Self {
        Self { path }
    }

    /// The default location, `None` when `LOCALAPPDATA` is not set.
    pub fn default_location() -> Option<Self> {
        let base = std::env::var_os("LOCALAPPDATA")?;
        Some(Self::new(
            PathBuf::from(base)
                .join("desktop-but-better")
                .join("taskbar-state.txt"),
        ))
    }

    pub fn path(&self) -> &std::path::Path {
        &self.path
    }
}

impl StateStore for FileStore {
    fn read(&self) -> Result<Option<String>> {
        match std::fs::read_to_string(&self.path) {
            Ok(t) => Ok(Some(t)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    fn write(&self, s: &StateFile) -> Result<()> {
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let mut tmp = self.path.clone().into_os_string();
        tmp.push(".tmp");
        let tmp = PathBuf::from(tmp);
        let written = (|| {
            let mut f = std::fs::File::create(&tmp)?;
            f.write_all(state::serialize(s).as_bytes())?;
            f.sync_all()?; // on disk before the rename: a crash never leaves a renamed empty file
            drop(f);
            // MoveFileExW with MOVEFILE_REPLACE_EXISTING on Windows (6.1).
            std::fs::rename(&tmp, &self.path)
        })();
        if let Err(e) = written {
            let _ = std::fs::remove_file(&tmp);
            return Err(e.into());
        }
        Ok(())
    }

    fn delete(&self) -> Result<()> {
        match std::fs::remove_file(&self.path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e.into()),
        }
    }
}

/// Who writes the state file: this process (6.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Identity {
    pub pid: u32,
    /// Process creation time (`FILETIME` as u64).
    pub created: u64,
}

/// Result of [`Guard::start`].
pub enum Started<S: Shell, T: StateStore> {
    /// The state file is written; the guard may now change the desktop.
    Guard(Box<Guard<S, T>>),
    /// The state file names a live process: change nothing and exit (6.1).
    AnotherInstance,
    /// No taskbar yet (explorer starting or gone): nothing read, nothing written. Retry when one appears.
    NoTaskbar,
    /// A taskbar exists but explorer did not answer `ABM_GETSTATE` (busy, or hung): nothing read, nothing written. Retry
    /// on the next natural event.
    NoAnswer,
}

/// How a call to [`Guard::hide_sweep`] ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SweepOutcome {
    /// Steps 2 to 8 ran (some may have had nothing to do).
    #[default]
    Ran,
    /// A sweep was already running; it will ask for a rerun.
    Reentered,
    /// Fight breaker back-off (5.6); `arm_timer_ms` is `Some` only for the first sweep of a back-off.
    BackOff { arm_timer_ms: Option<u64> },
    /// No taskbar (explorer not up).
    NoTaskbars,
}

/// What a hide sweep did and what the caller must arm.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SweepReport {
    pub outcome: SweepOutcome,
    /// Windows we asked to hide.
    pub hid: usize,
    pub autohide_written: bool,
    pub focus_moved: bool,
    /// Arm the settle timer for this long (restarts the schedule). The first settle also runs the confirm check.
    pub settle_ms: Option<u64>,
    /// The write was held back (rate limit or re-assert delay): sweep again after this long.
    pub write_retry_ms: Option<u64>,
    pub backoff: Option<BackoffEntry>,
    /// Arm or cancel the re-assert timer after an inline auto-hide check.
    pub reassert: Option<ReassertTimer>,
    /// A request came in while the sweep ran: the caller requests another sweep.
    pub rerun: bool,
}

/// What a restore did (5.8).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RestoreReport {
    /// Taskbars found fresh.
    pub taskbars: usize,
    /// `ABM_SETSTATE` was sent with this value; `None` when the state already matched, when the auto-hide setting is to
    /// be left alone, or when the send was skipped.
    pub autohide_set: Option<bool>,
    /// The auto-hide value the restore put or left in place (`None` when it was left alone: no state file).
    pub target: Option<bool>,
    /// Hidden windows we asked to show.
    pub shown: usize,
    /// The primary taskbar is hung: the synchronous app-bar write was skipped (5.7 rule 6).
    pub skipped_hung: bool,
    /// The app-bar write failed.
    pub autohide_failed: bool,
    /// `ABM_GETSTATE` got no answer, so the restore value could not be worked out and no `ABM_SETSTATE` was sent.
    pub autohide_unread: bool,
}

impl RestoreReport {
    /// Everything that had to happen did: safe to delete the state file.
    pub fn complete(&self) -> bool {
        self.taskbars > 0 && !self.skipped_hung && !self.autohide_failed && !self.autohide_unread
    }
}

fn on_off(v: bool) -> &'static str {
    if v {
        "on"
    } else {
        "off"
    }
}

/// One guard: the shell, the state store, the policy and the auto-hide tracker, owned by the main thread (9.3).
pub struct Guard<S: Shell, T: StateStore> {
    shell: S,
    store: T,
    me: Identity,
    policy: Policy,
    tracker: AutohideTracker,
    /// The tracker's `restore_autohide` changed and the state file write failed: retry before any `ABM_SETSTATE`.
    state_dirty: bool,
    /// The `restore_autohide` value the state file holds now (what the watchdog and `--restore` will read).
    persisted: bool,
}

pub use restore::{
    end_session_job, end_session_restore, restore_from_store, restore_taskbars, restore_with_wait,
    state_claim, watchdog_restore, watchdog_run, AppBarRestore, EndSession, RetryOutcome,
    StateClaim, WatchdogOutcome,
};

#[cfg(test)]
mod tests;

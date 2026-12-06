//! PURE: the decisions behind the restore guarantees (docs/taskbar-hide-restore.md 6.2 to 6.6, 9.3). Build step 7. No OS
//! calls; compiles and tests on any OS. The OS layer (`os::windows::{proc, session, wait}`) only carries them out.

use crate::state::{self, StateFile};
use crate::{Error, Result};
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU8, Ordering};

/// The watchdog is respawned at most this many times per run (5.4 C).
pub const MAX_WATCHDOG_RESPAWNS: u32 = 3;
/// Console handler: how long it waits for the main thread's restore (6.5).
pub const CONSOLE_RESTORE_WAIT_MS: u32 = 4000;
/// `WM_ENDSESSION`: how long the app-bar worker may take (6.5).
pub const END_SESSION_WAIT_MS: u64 = 1000;
/// `dbb --restore` and the watchdog: how long to wait for a taskbar when explorer is down (6.6 step 2).
pub const RESTORE_WAIT_MS: u64 = 30_000;
/// `--debug-panic` / `--debug-crash`: delay after the guard started (10).
pub const DEBUG_FAULT_DELAY_MS: u32 = 5000;

/// The only data other threads see (9.3): atomics, no locks. The panic hook, the console handler thread and the
/// end-session handler read them; the main thread writes them.
#[derive(Debug)]
pub struct Shared {
    /// 0 / 1: the `restore_autohide` value in the state file; `UNARMED`: the guard has not started, nothing was changed.
    restore_autohide: AtomicU8,
    watchdog_alive: AtomicBool,
    /// Compare-and-swap: only one restore path runs per process.
    restored: AtomicBool,
    /// The hidden window (0 = none), for the console handler thread.
    hwnd: AtomicIsize,
}

const UNARMED: u8 = 2;

impl Shared {
    pub const fn new() -> Self {
        Self {
            restore_autohide: AtomicU8::new(UNARMED),
            watchdog_alive: AtomicBool::new(false),
            restored: AtomicBool::new(false),
            hwnd: AtomicIsize::new(0),
        }
    }

    /// The state file holds `restore` (written at start and after each adoption).
    pub fn arm(&self, restore: bool) {
        self.restore_autohide
            .store(u8::from(restore), Ordering::Release);
    }

    /// `None` until the guard has written its first state file: there is nothing to restore before that.
    pub fn restore_autohide(&self) -> Option<bool> {
        match self.restore_autohide.load(Ordering::Acquire) {
            UNARMED => None,
            v => Some(v != 0),
        }
    }

    pub fn set_watchdog_alive(&self, alive: bool) {
        self.watchdog_alive.store(alive, Ordering::Release);
    }

    pub fn watchdog_alive(&self) -> bool {
        self.watchdog_alive.load(Ordering::Acquire)
    }

    /// `true` for the first caller only: that path runs the restore.
    pub fn claim_restore(&self) -> bool {
        self.restored
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
    }

    /// Gives the claim back: the path that claimed it did not complete the restore (the state file stays), so a later path
    /// (a retry, `dbb --quit`) may run it. Only the caller of a successful [`claim_restore`](Self::claim_restore) may call it.
    pub fn release_restore(&self) {
        self.restored.store(false, Ordering::Release);
    }

    pub fn set_hwnd(&self, hwnd: isize) {
        self.hwnd.store(hwnd, Ordering::Release);
    }

    pub fn hwnd(&self) -> isize {
        self.hwnd.load(Ordering::Acquire)
    }
}

impl Default for Shared {
    fn default() -> Self {
        Self::new()
    }
}

/// The process-wide instance.
pub static SHARED: Shared = Shared::new();

/// What to do when the watchdog process exited (5.4 C).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Respawn {
    Yes { attempt: u32 },
    GiveUp,
}

/// Counts watchdog exits: respawn up to [`MAX_WATCHDOG_RESPAWNS`] times, then stop (a watchdog that dies at once, for
/// example because the exe is gone, must not loop).
#[derive(Debug, Default)]
pub struct WatchdogSupervisor {
    respawns: u32,
}

impl WatchdogSupervisor {
    pub const fn new() -> Self {
        Self { respawns: 0 }
    }

    /// The watchdog's process handle was signaled.
    pub fn on_exit(&mut self) -> Respawn {
        if self.respawns >= MAX_WATCHDOG_RESPAWNS {
            return Respawn::GiveUp;
        }
        self.respawns += 1;
        Respawn::Yes {
            attempt: self.respawns,
        }
    }
}

/// What the watchdog does once the main process is gone (6.4 step 2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WatchdogAction {
    /// No state file: the main process restored and exited cleanly.
    Exit,
    /// The file names the process that died: run the restore with the file's value.
    Restore,
    /// The file names another process (a newer instance already took over): leave everything alone.
    NotOurs,
    /// Unparsable: the original is unknown, so show the hidden windows and leave the setting (6.6 step 3).
    Corrupt,
}

/// `file`: the state file text, read only after the wait. `parent`: pid and creation time of the process that died, from
/// the handle the watchdog holds; `None` when they cannot be read (then nothing proves the file is ours).
pub fn watchdog_action(file: Option<&str>, parent: Option<(u32, u64)>) -> WatchdogAction {
    let Some(text) = file else {
        return WatchdogAction::Exit;
    };
    let Ok(StateFile {
        pid, pid_created, ..
    }) = state::parse(text)
    else {
        return WatchdogAction::Corrupt;
    };
    if parent == Some((pid, pid_created)) {
        WatchdogAction::Restore
    } else {
        WatchdogAction::NotOurs
    }
}

pub const CTRL_C_EVENT: u32 = 0;
pub const CTRL_BREAK_EVENT: u32 = 1;
pub const CTRL_CLOSE_EVENT: u32 = 2;

/// Console control events that make the handler post `WM_CLOSE` (6.5). Logoff and shutdown reach only services; the
/// window messages handle those.
pub fn ctrl_closes(ctrl_type: u32) -> bool {
    matches!(
        ctrl_type,
        CTRL_C_EVENT | CTRL_BREAK_EVENT | CTRL_CLOSE_EVENT
    )
}

/// Start-up refusal below the build floor (10, 14). `build` is `None` when `RtlGetVersion` failed: the floor cannot be
/// verified, so nothing is changed either.
pub fn floor_gate(build: Option<u32>) -> Result<()> {
    match build {
        Some(b) if state::build_supported(b) => Ok(()),
        Some(build) => Err(Error::BelowFloor { build }),
        None => Err(Error::Os {
            code: 0,
            op: "RtlGetVersion",
        }),
    }
}

#[cfg(test)]
mod tests;

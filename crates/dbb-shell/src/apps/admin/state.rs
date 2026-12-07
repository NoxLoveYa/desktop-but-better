//! Whether the admin helper can be used right now: one atomic the UI thread reads at every activation (no lock, no
//! waiting) and the worker thread writes. Pure rules around it are tested; the atomics are plain storage.

use std::sync::atomic::{AtomicU32, AtomicU8, Ordering};

use dbb_admin_helper::client::ConnectError;

/// The helper as dbb-shell sees it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum HelperState {
    /// `apps.admin_windows` is off: nothing runs.
    Off,
    /// The task is being started and the pipe connected (a bounded wait on the worker thread, never on the UI thread).
    Starting,
    /// Connected and shaken hands: elevated windows go to the helper.
    Ready,
    /// The helper speaks another protocol version: switch the setting off and on to update it.
    OutOfDate,
    /// The helper refused this `dbb-shell.exe` (it is not the one registered at setup).
    Rejected,
    /// Not running or the connection broke (the task is missing, the helper ended, a call timed out).
    Failed,
}

impl HelperState {
    fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::Starting,
            2 => Self::Ready,
            3 => Self::OutOfDate,
            4 => Self::Rejected,
            5 => Self::Failed,
            _ => Self::Off,
        }
    }

    /// For the log line of a window that cannot go to the helper.
    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Starting => "starting",
            Self::Ready => "ready",
            Self::OutOfDate => "out of date",
            Self::Rejected => "refused this program",
            Self::Failed => "not running",
        }
    }
}

static STATE: AtomicU8 = AtomicU8::new(HelperState::Off as u8);
static HELPER_PID: AtomicU32 = AtomicU32::new(0);

/// The state now.
pub fn state() -> HelperState {
    HelperState::from_u8(STATE.load(Ordering::Acquire))
}

pub(super) fn set(s: HelperState) {
    STATE.store(s as u8, Ordering::Release);
    if s != HelperState::Ready {
        HELPER_PID.store(0, Ordering::Release);
    }
}

/// Ready, with the helper's process id (for `AllowSetForegroundWindow`).
pub(super) fn set_ready(pid: u32) {
    HELPER_PID.store(pid, Ordering::Release);
    STATE.store(HelperState::Ready as u8, Ordering::Release);
}

/// The helper's process id while it is ready, `0` otherwise.
pub fn helper_pid() -> u32 {
    HELPER_PID.load(Ordering::Acquire)
}

/// The state a failed connect leaves.
pub fn after_connect_error(e: &ConnectError) -> HelperState {
    match e {
        ConnectError::Version(_) => HelperState::OutOfDate,
        ConnectError::Rejected(_) => HelperState::Rejected,
        ConnectError::NoPipe
        | ConnectError::Open(_)
        | ConnectError::WrongServer(_)
        | ConnectError::NotElevated(_)
        | ConnectError::Handshake(_) => HelperState::Failed,
    }
}

#[cfg(test)]
mod tests;

//! Power and account: shutdown flags, reasons, display name, pending updates (start-launcher.md §7, §7.1).
//!
//! * [`shutdown_flags`] and [`reason`] are pure: which `InitiateShutdownW` flags and shutdown reason each action uses.
//!   No action carries `SHUTDOWN_FORCE_SELF` or a grace flag, so apps keep their chance to save or cancel. Only the four
//!   "anyway" actions carry `SHUTDOWN_FORCE_OTHERS`, and the launcher offers them only after Windows refused the plain
//!   one with [`PowerError::OthersSignedIn`]: the first attempt never forces.
//! * [`perform`] runs the action. It blocks (`InitiateShutdownW` and `ExitWindowsEx` return once Windows accepted the
//!   request; **Sleep returns only after the PC has resumed**), so the caller runs it on a short-lived worker after the
//!   panel closed. **No test calls it.**
//! * [`fast_startup`], [`modern_standby`] and [`user_display_name`] read system state, once per call, no caching.
//! * [`updates`] asks the Windows Update Agent whether a restart is pending.

mod name;
mod privilege;
pub mod updates;

use std::fmt;

use windows::{
    core::PCWSTR,
    Win32::{
        Foundation::{
            ERROR_SHUTDOWN_IN_PROGRESS, ERROR_SHUTDOWN_IS_SCHEDULED,
            ERROR_SHUTDOWN_USERS_LOGGED_ON, ERROR_SUCCESS, WIN32_ERROR,
        },
        System::{
            Power::{GetPwrCapabilities, SetSuspendState, SYSTEM_POWER_CAPABILITIES},
            Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD},
            Shutdown::{
                ExitWindowsEx, InitiateShutdownW, LockWorkStation, EWX_LOGOFF,
                SHTDN_REASON_FLAG_PLANNED, SHTDN_REASON_MAJOR_OPERATINGSYSTEM,
                SHTDN_REASON_MAJOR_OTHER, SHTDN_REASON_MINOR_HOTFIX, SHTDN_REASON_MINOR_OTHER,
                SHUTDOWN_FLAGS, SHUTDOWN_FORCE_OTHERS, SHUTDOWN_HYBRID, SHUTDOWN_INSTALL_UPDATES,
                SHUTDOWN_POWEROFF, SHUTDOWN_REASON, SHUTDOWN_RESTART,
            },
        },
    },
};

pub use name::user_display_name;
use privilege::ShutdownPrivilege;

/// One power or account action of the launcher (the panel's `Power` maps onto it one to one).
///
/// The four `…Anyway` actions are the shutdown family with `SHUTDOWN_FORCE_OTHERS`: they sign other users out without
/// asking them. They exist as their own actions, not as a flag, so the launcher can show them as their own armed rows
/// (second Enter, like the plain ones) and a plain action can never force by accident. See [`PowerAction::anyway`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PowerAction {
    Lock,
    Sleep,
    SignOut,
    Restart,
    ShutDown,
    UpdateRestart,
    UpdateShutDown,
    RestartAnyway,
    ShutDownAnyway,
    UpdateRestartAnyway,
    UpdateShutDownAnyway,
}

impl PowerAction {
    /// The "anyway" twin of a restart or shutdown action (the one that also signs other users out), or `None` for the
    /// actions that have none (lock, sleep, sign out) and for the twins themselves.
    pub fn anyway(self) -> Option<Self> {
        match self {
            Self::Restart => Some(Self::RestartAnyway),
            Self::ShutDown => Some(Self::ShutDownAnyway),
            Self::UpdateRestart => Some(Self::UpdateRestartAnyway),
            Self::UpdateShutDown => Some(Self::UpdateShutDownAnyway),
            _ => None,
        }
    }

    /// Whether this is one of the four "anyway" actions (`SHUTDOWN_FORCE_OTHERS`).
    pub fn forces_others(self) -> bool {
        matches!(
            self,
            Self::RestartAnyway
                | Self::ShutDownAnyway
                | Self::UpdateRestartAnyway
                | Self::UpdateShutDownAnyway
        )
    }
}

/// Why [`perform`] did not start an action.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PowerError {
    /// Windows refused a restart or shutdown because other users are signed in to this PC
    /// (`ERROR_SHUTDOWN_USERS_LOGGED_ON`). The launcher then offers the action's [`PowerAction::anyway`] twin.
    OthersSignedIn,
    /// A shutdown is already scheduled (`ERROR_SHUTDOWN_IS_SCHEDULED`); the request was not made.
    Scheduled,
    /// Any other failure: the call and its message.
    Other(String),
}

impl fmt::Display for PowerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::OthersSignedIn => f.write_str("Someone else is still signed in to this PC."),
            Self::Scheduled => f.write_str("A shutdown is already scheduled."),
            Self::Other(text) => f.write_str(text),
        }
    }
}

impl std::error::Error for PowerError {}

/// The `InitiateShutdownW` flags of an action, or `None` when the action does not go through that call (lock, sleep and
/// sign out use their own APIs). Never `SHUTDOWN_FORCE_SELF` or `SHUTDOWN_GRACE_OVERRIDE`; `SHUTDOWN_FORCE_OTHERS` only
/// for the "anyway" actions.
///
/// `ShutDown` is hybrid (Fast Startup) only when `fast_startup` is on: without the flag Windows 8 and later always does
/// a full shutdown. `UpdateShutDown` is never hybrid, whatever Fast Startup says: updates install on a full shutdown.
pub fn shutdown_flags(a: PowerAction, fast_startup: bool) -> Option<u32> {
    use PowerAction as A;
    let flags = match a {
        A::Lock | A::Sleep | A::SignOut => return None,
        A::Restart | A::RestartAnyway => SHUTDOWN_RESTART.0,
        A::ShutDown | A::ShutDownAnyway if fast_startup => SHUTDOWN_POWEROFF.0 | SHUTDOWN_HYBRID.0,
        A::ShutDown | A::ShutDownAnyway => SHUTDOWN_POWEROFF.0,
        A::UpdateRestart | A::UpdateRestartAnyway => {
            SHUTDOWN_RESTART.0 | SHUTDOWN_INSTALL_UPDATES.0
        }
        A::UpdateShutDown | A::UpdateShutDownAnyway => {
            SHUTDOWN_POWEROFF.0 | SHUTDOWN_INSTALL_UPDATES.0
        }
    };
    Some(if a.forces_others() {
        flags | SHUTDOWN_FORCE_OTHERS.0
    } else {
        flags
    })
}

/// The shutdown reason code of an action: planned, and never zero (a zero reason is logged as unplanned and can slow
/// the shutdown). The update actions use "Operating System: Hot fix (Planned)", the others "Other (Planned)".
pub fn reason(a: PowerAction) -> u32 {
    let planned = SHTDN_REASON_FLAG_PLANNED.0;
    match a {
        PowerAction::UpdateRestart
        | PowerAction::UpdateShutDown
        | PowerAction::UpdateRestartAnyway
        | PowerAction::UpdateShutDownAnyway => {
            SHTDN_REASON_MAJOR_OPERATINGSYSTEM.0 | SHTDN_REASON_MINOR_HOTFIX.0 | planned
        }
        _ => SHTDN_REASON_MAJOR_OTHER.0 | SHTDN_REASON_MINOR_OTHER.0 | planned,
    }
}

/// Whether Fast Startup is on: `HiberbootEnabled` under `HKLM\SYSTEM\CurrentControlSet\Control\Session Manager\Power`
/// (readable by a standard user). Missing or unreadable counts as off, which gives a full shutdown.
pub fn fast_startup() -> bool {
    let mut value = 0u32;
    let mut size = size_of::<u32>() as u32;
    // SAFETY: `value` and `size` outlive the call; `size` is the byte size of `value`.
    let status = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            windows::core::w!(r"SYSTEM\CurrentControlSet\Control\Session Manager\Power"),
            windows::core::w!("HiberbootEnabled"),
            RRF_RT_REG_DWORD,
            None,
            Some((&raw mut value).cast()),
            Some(&mut size),
        )
    };
    status == ERROR_SUCCESS && value != 0
}

/// Whether this PC uses Modern Standby (`GetPwrCapabilities`: `AoAc`). The sleep row is shown either way.
pub fn modern_standby() -> bool {
    let mut caps = SYSTEM_POWER_CAPABILITIES::default();
    // SAFETY: `caps` is a valid out structure for the call.
    unsafe { GetPwrCapabilities(&mut caps) && caps.AoAc }
}

/// Runs the action. Blocking: call it on a short-lived worker after the panel closed. **Never call it from a test.**
///
/// Lock acts at once. Sleep and the shutdown family enable `SE_SHUTDOWN_NAME` on our own token for the call (an
/// ordinary user may, for the PC they are signed in to) and put the token back as it was after it. **Sleep returns only
/// after the PC has resumed**, so the worker for it may be parked for hours.
///
/// The first attempt never forces: the plain restart and shutdown actions fail with [`PowerError::OthersSignedIn`] when
/// other users are signed in, and the launcher then offers the [`PowerAction::anyway`] twin. A shutdown that is already
/// in progress counts as done (one `warn` line); one that is only scheduled is [`PowerError::Scheduled`]. `Ok` means
/// Windows accepted the request; apps or the system may still stop it.
pub fn perform(a: PowerAction) -> Result<(), PowerError> {
    use PowerAction as A;
    match a {
        A::Lock => {
            // SAFETY: a plain call without arguments.
            unsafe { LockWorkStation() }.map_err(|e| other(format!("LockWorkStation failed: {e}")))
        }
        A::Sleep => {
            let _privilege = ShutdownPrivilege::enable().map_err(PowerError::Other)?;
            // SAFETY: a plain call; the three flags are hibernate, force and wake events disabled.
            if unsafe { SetSuspendState(false, false, false) } {
                Ok(())
            } else {
                Err(other(format!(
                    "SetSuspendState failed: {}",
                    windows::core::Error::from_thread()
                )))
            }
        }
        A::SignOut => {
            // SAFETY: a plain call; no force flag, so apps may stop the sign out.
            unsafe { ExitWindowsEx(EWX_LOGOFF, SHUTDOWN_REASON(reason(a))) }
                .map_err(|e| other(format!("ExitWindowsEx failed: {e}")))
        }
        _ => {
            let _privilege = ShutdownPrivilege::enable().map_err(PowerError::Other)?;
            let flags = shutdown_flags(a, fast_startup()).unwrap_or_default();
            // SAFETY: null machine name and message (this PC, no text); no grace period.
            let code = unsafe {
                InitiateShutdownW(
                    PCWSTR::null(),
                    PCWSTR::null(),
                    0,
                    SHUTDOWN_FLAGS(flags),
                    SHUTDOWN_REASON(reason(a)),
                )
            };
            shutdown_result(WIN32_ERROR(code))
        }
    }
}

fn other(text: String) -> PowerError {
    PowerError::Other(text)
}

/// Maps the `InitiateShutdownW` result: success, "already in progress" (a warning, still done), the two refusals the
/// launcher can act on, or an error text.
fn shutdown_result(code: WIN32_ERROR) -> Result<(), PowerError> {
    if code == ERROR_SUCCESS {
        Ok(())
    } else if code == ERROR_SHUTDOWN_IN_PROGRESS {
        log::warn!(
            "shutdown request ignored: a shutdown is already in progress ({})",
            code.0
        );
        Ok(())
    } else if code == ERROR_SHUTDOWN_IS_SCHEDULED {
        Err(PowerError::Scheduled)
    } else if code == ERROR_SHUTDOWN_USERS_LOGGED_ON {
        Err(PowerError::OthersSignedIn)
    } else {
        Err(other(format!(
            "InitiateShutdownW failed: {}",
            windows::core::Error::from(code.to_hresult())
        )))
    }
}

#[cfg(test)]
mod tests;

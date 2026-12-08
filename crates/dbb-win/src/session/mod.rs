//! Power and account: shutdown flags, reasons, display name, pending updates (start-launcher.md §7, §7.1).
//!
//! * [`shutdown_flags`] and [`reason`] are pure: which `InitiateShutdownW` flags and shutdown reason each action uses.
//!   No action ever carries a force or grace flag, so apps keep their chance to save or cancel.
//! * [`perform`] runs the action. It blocks (`InitiateShutdownW` and `ExitWindowsEx` return once Windows accepted the
//!   request), so the caller runs it on a short-lived worker after the panel closed. **No test calls it.**
//! * [`fast_startup`], [`modern_standby`] and [`user_display_name`] read system state, once per call, no caching.
//! * [`updates`] asks the Windows Update Agent whether a restart is pending.

pub mod updates;

use windows::{
    core::PWSTR,
    Win32::{
        Foundation::{
            CloseHandle, GetLastError, SetLastError, ERROR_MORE_DATA, ERROR_NOT_ALL_ASSIGNED,
            ERROR_SHUTDOWN_IN_PROGRESS, ERROR_SHUTDOWN_IS_SCHEDULED, ERROR_SUCCESS, HANDLE,
            WIN32_ERROR,
        },
        Security::{
            AdjustTokenPrivileges,
            Authentication::Identity::{GetUserNameExW, NameDisplay},
            LookupPrivilegeValueW, LUID_AND_ATTRIBUTES, SE_PRIVILEGE_ENABLED, SE_SHUTDOWN_NAME,
            TOKEN_ADJUST_PRIVILEGES, TOKEN_PRIVILEGES,
        },
        System::{
            Power::{GetPwrCapabilities, SetSuspendState, SYSTEM_POWER_CAPABILITIES},
            Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD},
            Shutdown::{
                ExitWindowsEx, InitiateShutdownW, LockWorkStation, EWX_LOGOFF,
                SHTDN_REASON_FLAG_PLANNED, SHTDN_REASON_MAJOR_OPERATINGSYSTEM,
                SHTDN_REASON_MAJOR_OTHER, SHTDN_REASON_MINOR_HOTFIX, SHTDN_REASON_MINOR_OTHER,
                SHUTDOWN_FLAGS, SHUTDOWN_HYBRID, SHUTDOWN_INSTALL_UPDATES, SHUTDOWN_POWEROFF,
                SHUTDOWN_REASON, SHUTDOWN_RESTART,
            },
            Threading::{GetCurrentProcess, OpenProcessToken},
            WindowsProgramming::GetUserNameW,
        },
    },
};

/// One power or account action of the launcher (the panel's `Power` maps onto it one to one).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PowerAction {
    Lock,
    Sleep,
    SignOut,
    Restart,
    ShutDown,
    UpdateRestart,
    UpdateShutDown,
}

/// The `InitiateShutdownW` flags of an action, or `None` when the action does not go through that call (lock, sleep and
/// sign out use their own APIs). Never `SHUTDOWN_FORCE_SELF`, `SHUTDOWN_FORCE_OTHERS` or `SHUTDOWN_GRACE_OVERRIDE`.
///
/// `ShutDown` is hybrid (Fast Startup) only when `fast_startup` is on: without the flag Windows 8 and later always does
/// a full shutdown. `UpdateShutDown` is never hybrid, whatever Fast Startup says: updates install on a full shutdown.
pub fn shutdown_flags(a: PowerAction, fast_startup: bool) -> Option<u32> {
    let flags = match a {
        PowerAction::Lock | PowerAction::Sleep | PowerAction::SignOut => return None,
        PowerAction::Restart => SHUTDOWN_RESTART.0,
        PowerAction::ShutDown if fast_startup => SHUTDOWN_POWEROFF.0 | SHUTDOWN_HYBRID.0,
        PowerAction::ShutDown => SHUTDOWN_POWEROFF.0,
        PowerAction::UpdateRestart => SHUTDOWN_RESTART.0 | SHUTDOWN_INSTALL_UPDATES.0,
        PowerAction::UpdateShutDown => SHUTDOWN_POWEROFF.0 | SHUTDOWN_INSTALL_UPDATES.0,
    };
    Some(flags)
}

/// The shutdown reason code of an action: planned, and never zero (a zero reason is logged as unplanned and can slow
/// the shutdown). The update actions use "Operating System: Hot fix (Planned)", the others "Other (Planned)".
pub fn reason(a: PowerAction) -> u32 {
    let planned = SHTDN_REASON_FLAG_PLANNED.0;
    match a {
        PowerAction::UpdateRestart | PowerAction::UpdateShutDown => {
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
/// Lock acts at once. Sleep and the shutdown family enable `SE_SHUTDOWN_NAME` on our own token first (an ordinary user
/// may, for the PC they are signed in to). `ERROR_SHUTDOWN_IN_PROGRESS` and `ERROR_SHUTDOWN_IS_SCHEDULED` are one
/// `warn` line and count as done. `Ok` means Windows accepted the request; apps or the system may still stop it.
pub fn perform(a: PowerAction) -> Result<(), String> {
    match a {
        PowerAction::Lock => {
            // SAFETY: a plain call without arguments.
            unsafe { LockWorkStation() }.map_err(|e| format!("LockWorkStation failed: {e}"))
        }
        PowerAction::Sleep => {
            enable_shutdown_privilege()?;
            // SAFETY: a plain call; the three flags are hibernate, force and wake events disabled.
            if unsafe { SetSuspendState(false, false, false) } {
                Ok(())
            } else {
                Err(format!(
                    "SetSuspendState failed: {}",
                    windows::core::Error::from_thread()
                ))
            }
        }
        PowerAction::SignOut => {
            // SAFETY: a plain call; no force flag, so apps may stop the sign out.
            unsafe { ExitWindowsEx(EWX_LOGOFF, SHUTDOWN_REASON(reason(a))) }
                .map_err(|e| format!("ExitWindowsEx failed: {e}"))
        }
        PowerAction::Restart
        | PowerAction::ShutDown
        | PowerAction::UpdateRestart
        | PowerAction::UpdateShutDown => {
            enable_shutdown_privilege()?;
            let flags = shutdown_flags(a, fast_startup()).unwrap_or_default();
            // SAFETY: null machine name and message (this PC, no text); no grace period.
            let code = unsafe {
                InitiateShutdownW(
                    windows::core::PCWSTR::null(),
                    windows::core::PCWSTR::null(),
                    0,
                    SHUTDOWN_FLAGS(flags),
                    SHUTDOWN_REASON(reason(a)),
                )
            };
            shutdown_result(WIN32_ERROR(code))
        }
    }
}

/// Maps the `InitiateShutdownW` result: success, one of the two "already on its way" codes (a warning, still done), or
/// an error text.
fn shutdown_result(code: WIN32_ERROR) -> Result<(), String> {
    if code == ERROR_SUCCESS {
        Ok(())
    } else if code == ERROR_SHUTDOWN_IN_PROGRESS || code == ERROR_SHUTDOWN_IS_SCHEDULED {
        log::warn!(
            "shutdown request ignored: a shutdown is already in progress or scheduled ({})",
            code.0
        );
        Ok(())
    } else {
        Err(format!(
            "InitiateShutdownW failed: {}",
            windows::core::Error::from(code.to_hresult())
        ))
    }
}

/// Enables `SE_SHUTDOWN_NAME` on this process's token.
fn enable_shutdown_privilege() -> Result<(), String> {
    let mut token = HANDLE::default();
    // SAFETY: `token` is a valid out handle; it is closed below.
    unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_ADJUST_PRIVILEGES, &mut token) }
        .map_err(|e| format!("OpenProcessToken failed: {e}"))?;
    let result = adjust_privilege(token);
    // SAFETY: `token` came from `OpenProcessToken` and is closed once.
    let _ = unsafe { CloseHandle(token) };
    result
}

fn adjust_privilege(token: HANDLE) -> Result<(), String> {
    let mut privileges = TOKEN_PRIVILEGES {
        PrivilegeCount: 1,
        ..Default::default()
    };
    privileges.Privileges[0] = LUID_AND_ATTRIBUTES {
        Attributes: SE_PRIVILEGE_ENABLED,
        ..Default::default()
    };
    // SAFETY: the name is a static wide string and the LUID field is a valid out slot.
    unsafe { LookupPrivilegeValueW(None, SE_SHUTDOWN_NAME, &mut privileges.Privileges[0].Luid) }
        .map_err(|e| format!("LookupPrivilegeValueW failed: {e}"))?;
    // SAFETY: `privileges` holds one entry, as `PrivilegeCount` says. The call succeeds even when the privilege is not
    // held, so the last error is cleared first and read after.
    unsafe {
        SetLastError(ERROR_SUCCESS);
        AdjustTokenPrivileges(token, false, Some(&privileges), 0, None, None)
            .map_err(|e| format!("AdjustTokenPrivileges failed: {e}"))?;
        if GetLastError() == ERROR_NOT_ALL_ASSIGNED {
            return Err("the shutdown privilege is not held by this token".to_owned());
        }
    }
    Ok(())
}

/// The name the footer shows: `GetUserNameExW(NameDisplay)`, else `GetUserNameW`. `None` when both fail or are empty.
pub fn user_display_name() -> Option<String> {
    display_name_ex().or_else(user_name)
}

fn display_name_ex() -> Option<String> {
    let mut len = 0u32;
    // SAFETY: the first call only asks for the size (it fails with `ERROR_MORE_DATA` and sets `len`, in characters
    // with the terminator).
    unsafe {
        SetLastError(ERROR_SUCCESS);
        GetUserNameExW(NameDisplay, None, &mut len);
        if GetLastError() != ERROR_MORE_DATA || len == 0 {
            return None;
        }
    }
    let mut buf = vec![0u16; len as usize];
    // SAFETY: `buf` holds `len` characters, as the size says.
    if !unsafe { GetUserNameExW(NameDisplay, Some(PWSTR(buf.as_mut_ptr())), &mut len) } {
        return None;
    }
    wide_to_name(&buf)
}

fn user_name() -> Option<String> {
    let mut buf = [0u16; 257]; // UNLEN + 1
    let mut len = buf.len() as u32;
    // SAFETY: `buf` holds `len` characters, as the size says.
    unsafe { GetUserNameW(Some(PWSTR(buf.as_mut_ptr())), &mut len) }.ok()?;
    wide_to_name(&buf)
}

/// A wide buffer up to its first NUL as a trimmed string; `None` when that is empty.
fn wide_to_name(buf: &[u16]) -> Option<String> {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    let name = String::from_utf16_lossy(&buf[..end]);
    let name = name.trim();
    (!name.is_empty()).then(|| name.to_owned())
}

#[cfg(test)]
mod tests;

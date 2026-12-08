//! `SE_SHUTDOWN_NAME` on our own token: switched on for one call and put back as it was afterwards.

use windows::Win32::{
    Foundation::{
        CloseHandle, GetLastError, SetLastError, ERROR_NOT_ALL_ASSIGNED, ERROR_SUCCESS, HANDLE,
    },
    Security::{
        AdjustTokenPrivileges, LookupPrivilegeValueW, LUID_AND_ATTRIBUTES, SE_PRIVILEGE_ENABLED,
        SE_SHUTDOWN_NAME, TOKEN_ADJUST_PRIVILEGES, TOKEN_PRIVILEGES, TOKEN_QUERY,
    },
    System::Threading::{GetCurrentProcess, OpenProcessToken},
};

/// `SE_SHUTDOWN_NAME` enabled on this process's token while the guard lives. Dropping it gives the privilege back its
/// previous state (`PreviousState` of `AdjustTokenPrivileges`: a privilege that was already enabled stays enabled) and
/// closes the token. An ordinary user may enable the privilege for the PC they are signed in to.
pub(super) struct ShutdownPrivilege {
    token: HANDLE,
    previous: TOKEN_PRIVILEGES,
}

impl ShutdownPrivilege {
    pub(super) fn enable() -> Result<Self, String> {
        let mut token = HANDLE::default();
        // SAFETY: `token` is a valid out handle; the guard below closes it. `TOKEN_QUERY` is needed to read the previous
        // state.
        unsafe {
            OpenProcessToken(
                GetCurrentProcess(),
                TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY,
                &mut token,
            )
        }
        .map_err(|e| format!("OpenProcessToken failed: {e}"))?;
        let mut guard = Self {
            token,
            previous: TOKEN_PRIVILEGES::default(),
        };
        // On an error the guard drops here: nothing changed (no previous state), the token is closed.
        guard.previous = enable_on(token)?;
        Ok(guard)
    }
}

impl Drop for ShutdownPrivilege {
    fn drop(&mut self) {
        // SAFETY: the token is ours and open; `previous` is the state `AdjustTokenPrivileges` reported, with
        // `PrivilegeCount` entries filled. The token is closed once.
        unsafe {
            if changed(&self.previous) {
                let _ =
                    AdjustTokenPrivileges(self.token, false, Some(&self.previous), 0, None, None);
            }
            let _ = CloseHandle(self.token);
        }
    }
}

/// Whether the call changed a privilege: `PreviousState` lists only the privileges it modified, so a privilege that was
/// already enabled leaves it empty and there is nothing to put back.
pub(super) fn changed(previous: &TOKEN_PRIVILEGES) -> bool {
    previous.PrivilegeCount > 0
}

/// Enables the privilege and returns the state it replaced.
fn enable_on(token: HANDLE) -> Result<TOKEN_PRIVILEGES, String> {
    let mut wanted = TOKEN_PRIVILEGES {
        PrivilegeCount: 1,
        ..Default::default()
    };
    wanted.Privileges[0] = LUID_AND_ATTRIBUTES {
        Attributes: SE_PRIVILEGE_ENABLED,
        ..Default::default()
    };
    // SAFETY: the name is a static wide string and the LUID field is a valid out slot.
    unsafe { LookupPrivilegeValueW(None, SE_SHUTDOWN_NAME, &mut wanted.Privileges[0].Luid) }
        .map_err(|e| format!("LookupPrivilegeValueW failed: {e}"))?;
    let mut previous = TOKEN_PRIVILEGES::default();
    let mut returned = 0u32;
    // SAFETY: `wanted` holds one entry, as `PrivilegeCount` says; `previous` has room for the one privilege that can
    // change. The call succeeds even when the privilege is not held, so the last error is cleared first and read after.
    unsafe {
        SetLastError(ERROR_SUCCESS);
        AdjustTokenPrivileges(
            token,
            false,
            Some(&wanted),
            size_of::<TOKEN_PRIVILEGES>() as u32,
            Some(&mut previous),
            Some(&mut returned),
        )
        .map_err(|e| format!("AdjustTokenPrivileges failed: {e}"))?;
        if GetLastError() == ERROR_NOT_ALL_ASSIGNED {
            return Err("the shutdown privilege is not held by this token".to_owned());
        }
    }
    Ok(previous)
}

//! Reads the owner and the access list of a file or folder and asks [`crate::trust`] about each entry: only SYSTEM,
//! Administrators and TrustedInstaller may be able to write, delete or re-permission what the elevated task runs.

use std::{ffi::c_void, path::Path, ptr};

use windows::{
    core::{HSTRING, PWSTR},
    Win32::{
        Foundation::{LocalFree, ERROR_SUCCESS, HLOCAL},
        Security::{
            Authorization::{
                ConvertSidToStringSidW, ConvertStringSidToSidW, GetNamedSecurityInfoW,
                SetNamedSecurityInfoW, SE_FILE_OBJECT,
            },
            GetAce, ACCESS_ALLOWED_ACE, ACE_HEADER, ACL, DACL_SECURITY_INFORMATION,
            OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID,
        },
    },
};

use crate::trust::{ace_problem, owner_problem, ADMINISTRATORS_SID};

/// The smallest `ACCESS_ALLOWED_ACE`: header, mask and a SID of one sub-authority (8 + 12 bytes).
const MIN_ALLOWED_ACE: u16 = 20;

fn sid_text(sid: PSID) -> Option<String> {
    let mut text = PWSTR::null();
    // SAFETY: `sid` points at a SID inside the live security descriptor; the string is freed below after it is copied.
    unsafe {
        ConvertSidToStringSidW(sid, &mut text).ok()?;
        let s = text.to_string().ok();
        let _ = LocalFree(Some(HLOCAL(text.0.cast())));
        s
    }
}

/// The first thing wrong with the owner and the entries behind `owner` and `dacl`, `None` when all is fine.
///
/// # Safety
/// `owner` and `dacl` are what `GetNamedSecurityInfoW` returned, and their security descriptor is still alive.
unsafe fn first_problem(owner: PSID, dacl: *const ACL) -> Option<String> {
    if owner.0.is_null() {
        return Some("it has no owner".into());
    }
    if let Some(p) = owner_problem(&sid_text(owner)?) {
        return Some(p);
    }
    if dacl.is_null() {
        return Some("it has no access list, so everyone may change it".into());
    }
    // SAFETY: the caller guarantees `dacl` is a live ACL; `GetAce` returns a pointer inside it for an index below the count.
    for i in 0..u32::from(unsafe { (*dacl).AceCount }) {
        let mut entry: *mut c_void = ptr::null_mut();
        if unsafe { GetAce(dacl, i, &mut entry) }.is_err() || entry.is_null() {
            return Some("an access entry could not be read".into());
        }
        let header = unsafe { *entry.cast::<ACE_HEADER>() };
        let problem = if header.AceType == 0 {
            if header.AceSize < MIN_ALLOWED_ACE {
                return Some("an access entry is malformed".into());
            }
            let ace = unsafe { &*entry.cast::<ACCESS_ALLOWED_ACE>() };
            let sid = PSID(ptr::from_ref(&ace.SidStart).cast_mut().cast());
            match sid_text(sid) {
                Some(text) => ace_problem(0, header.AceFlags, ace.Mask, &text),
                None => Some("an access entry names an account that cannot be read".into()),
            }
        } else {
            ace_problem(header.AceType, header.AceFlags, 0, "")
        };
        if problem.is_some() {
            return problem;
        }
    }
    None
}

/// Makes the Administrators group the owner of `path`. A token whose default owner is the user (a policy setting) would
/// leave a folder it creates owned by the user, who could then rewrite its DACL: the owner is set explicitly, before
/// [`check`] judges the folder. The caller does this only for a folder it created itself, never for one that was already
/// there.
pub fn set_owner_administrators(path: &Path) -> Result<(), String> {
    let name = HSTRING::from(path.as_os_str());
    let mut sid = PSID::default();
    // SAFETY: the string is a constant; the SID is freed below after the call that uses it.
    unsafe { ConvertStringSidToSidW(&HSTRING::from(ADMINISTRATORS_SID), &mut sid) }
        .map_err(|e| format!("the Administrators group could not be named: {e}"))?;
    // SAFETY: `name` outlives the call; `sid` is a live SID.
    let status = unsafe {
        SetNamedSecurityInfoW(
            &name,
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION,
            Some(sid),
            None,
            None,
            None,
        )
    };
    // SAFETY: allocated by `ConvertStringSidToSidW` and not used again.
    let _ = unsafe { LocalFree(Some(HLOCAL(sid.0))) };
    if status == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(format!(
            "{}: its owner could not be set ({})",
            path.display(),
            status.0
        ))
    }
}

/// `Ok` when only SYSTEM, Administrators and TrustedInstaller own `path` and may write, delete or re-permission it;
/// `Err` with the first thing that says otherwise (or that the permissions could not be read: unknown is not safe).
pub fn check(path: &Path) -> Result<(), String> {
    let name = HSTRING::from(path.as_os_str());
    let mut owner = PSID::default();
    let mut dacl: *mut ACL = ptr::null_mut();
    let mut descriptor = PSECURITY_DESCRIPTOR::default();
    // SAFETY: `name` outlives the call; the outputs are live locals. The descriptor is freed below.
    let status = unsafe {
        GetNamedSecurityInfoW(
            &name,
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
            Some(&mut owner),
            None,
            Some(&mut dacl),
            None,
            &mut descriptor,
        )
    };
    if status != ERROR_SUCCESS {
        return Err(format!(
            "{}: its permissions could not be read ({})",
            path.display(),
            status.0
        ));
    }
    // SAFETY: `owner` and `dacl` point into `descriptor`, which is freed only after the call.
    let problem = unsafe { first_problem(owner, dacl) };
    // SAFETY: allocated by `GetNamedSecurityInfoW` and not used again.
    let _ = unsafe { LocalFree(Some(HLOCAL(descriptor.0))) };
    match problem {
        None => Ok(()),
        Some(p) => Err(format!("{}: {p}", path.display())),
    }
}

#[cfg(test)]
mod tests;

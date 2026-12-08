//! The account name the footer shows (start-launcher.md §7): the display name, else the local account's full name, else
//! the user name.

use windows::{
    core::{PCWSTR, PWSTR},
    Win32::{
        Foundation::{GetLastError, SetLastError, ERROR_MORE_DATA, ERROR_SUCCESS},
        NetworkManagement::NetManagement::{NetApiBufferFree, NetUserGetInfo, USER_INFO_10},
        Security::Authentication::Identity::{GetUserNameExW, NameDisplay},
        System::WindowsProgramming::GetUserNameW,
    },
};

/// `NERR_Success`: the `Net*` calls return it on success.
const NERR_SUCCESS: u32 = 0;

/// The name the footer shows: `GetUserNameExW(NameDisplay)`, else the local account's full name (`NetUserGetInfo`,
/// level 10: a local account has no display name for the first call), else `GetUserNameW`. `None` when all fail or are
/// empty.
pub fn user_display_name() -> Option<String> {
    display_name_ex().or_else(full_name).or_else(user_name)
}

pub(super) fn display_name_ex() -> Option<String> {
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

/// The "full name" field of this account in the local account database (Settings, "Your info" of a local account; a
/// Microsoft account's local entry carries it too). `None` for a domain account or an account without one.
pub(super) fn full_name() -> Option<String> {
    let user: Vec<u16> = user_name()?.encode_utf16().chain(Some(0)).collect();
    let mut buf: *mut u8 = std::ptr::null_mut();
    // SAFETY: `user` is NUL-terminated and outlives the call; level 10 fills `buf` with one `USER_INFO_10` that
    // `NetApiBufferFree` releases.
    let status = unsafe { NetUserGetInfo(PCWSTR::null(), PCWSTR(user.as_ptr()), 10, &mut buf) };
    if status != NERR_SUCCESS || buf.is_null() {
        return None;
    }
    // SAFETY: on success `buf` points at a `USER_INFO_10` whose strings live in the same buffer, read before the free.
    unsafe {
        let full = (*buf.cast::<USER_INFO_10>()).usri10_full_name;
        let name = (!full.is_null())
            .then(|| wide_to_name(full.as_wide()))
            .flatten();
        let _ = NetApiBufferFree(Some(buf.cast_const().cast()));
        name
    }
}

pub(super) fn user_name() -> Option<String> {
    let mut buf = [0u16; 257]; // UNLEN + 1
    let mut len = buf.len() as u32;
    // SAFETY: `buf` holds `len` characters, as the size says.
    unsafe { GetUserNameW(Some(PWSTR(buf.as_mut_ptr())), &mut len) }.ok()?;
    wide_to_name(&buf)
}

/// A wide buffer up to its first NUL as a trimmed string; `None` when that is empty.
pub(super) fn wide_to_name(buf: &[u16]) -> Option<String> {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    let name = String::from_utf16_lossy(&buf[..end]);
    let name = name.trim();
    (!name.is_empty()).then(|| name.to_owned())
}

//! `PATH` and `PATHEXT` as Windows builds them for a program that starts now: read from the registry, not from this
//! process's environment, which was fixed when dbb-shell started (docs/launcher-extras.md §3.2.3). After an "environment
//! changed" message this is where the new value is.

use windows::{
    core::PCWSTR,
    Win32::System::Registry::{
        RegGetValueW, HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_NOEXPAND,
        RRF_RT_REG_EXPAND_SZ, RRF_RT_REG_SZ,
    },
};

use super::{expand_env, wide};

/// The machine's environment key (under `HKEY_LOCAL_MACHINE`).
const MACHINE_ENV: &str = "SYSTEM\\CurrentControlSet\\Control\\Session Manager\\Environment";
/// The user's environment key (under `HKEY_CURRENT_USER`).
const USER_ENV: &str = "Environment";

/// The string value `name` of `root\sub`, as stored (a `REG_EXPAND_SZ` is not expanded); `None` when it is missing or of
/// another type.
fn value(root: HKEY, sub: &str, name: &str) -> Option<String> {
    let (sub, name) = (wide(sub), wide(name));
    let flags = RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ | RRF_NOEXPAND;
    let mut bytes = 0u32;
    // SAFETY: the first call only asks for the size; the strings are NUL-terminated and `bytes` outlives it.
    let sized = unsafe {
        RegGetValueW(
            root,
            PCWSTR(sub.as_ptr()),
            PCWSTR(name.as_ptr()),
            flags,
            None,
            None,
            Some(&mut bytes),
        )
    };
    if sized.is_err() || bytes < 2 {
        return None;
    }
    let mut buf = vec![0u16; (bytes as usize).div_ceil(2)];
    // SAFETY: `buf` holds `bytes` bytes, which is what the call may write.
    let read = unsafe {
        RegGetValueW(
            root,
            PCWSTR(sub.as_ptr()),
            PCWSTR(name.as_ptr()),
            flags,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut bytes),
        )
    };
    if read.is_err() {
        return None;
    }
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    Some(String::from_utf16_lossy(&buf[..len]))
}

/// The machine's and the user's value of `name`.
fn values(name: &str) -> (Option<String>, Option<String>) {
    (
        value(HKEY_LOCAL_MACHINE, MACHINE_ENV, name),
        value(HKEY_CURRENT_USER, USER_ENV, name),
    )
}

/// The machine's value, then the user's, joined with `;` as Windows does for `Path`; each is expanded first. Empty
/// values and a trailing `;` add no empty entry. `None` when neither exists (pure).
pub(crate) fn joined(
    machine: Option<&str>,
    user: Option<&str>,
    expand: impl Fn(&str) -> String,
) -> Option<String> {
    let parts: Vec<String> = [machine, user]
        .into_iter()
        .flatten()
        .map(|v| expand(v).trim_matches(';').to_owned())
        .filter(|v| !v.is_empty())
        .collect();
    (machine.is_some() || user.is_some()).then(|| parts.join(";"))
}

/// A variable that is not a path list: the user's value replaces the machine's, as Windows does; each is expanded. A
/// value that is empty counts as missing (pure).
pub(crate) fn overridden(
    machine: Option<&str>,
    user: Option<&str>,
    expand: impl Fn(&str) -> String,
) -> Option<String> {
    [user, machine]
        .into_iter()
        .flatten()
        .map(expand)
        .find(|v| !v.trim().is_empty())
}

/// The `PATH` a program started now gets: machine entries, then the user's. `None` when the registry gives none.
pub fn environment_path() -> Option<String> {
    let (machine, user) = values("Path");
    joined(machine.as_deref(), user.as_deref(), expand_env)
}

/// The `PATHEXT` a program started now gets. `None` when the registry gives none.
pub fn environment_pathext() -> Option<String> {
    let (machine, user) = values("PATHEXT");
    overridden(machine.as_deref(), user.as_deref(), expand_env)
}

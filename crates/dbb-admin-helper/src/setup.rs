//! Setup, status and removal of the helper (docs/window-switching.md 2.8).
//!
//! The helper runs elevated through a Task Scheduler task that runs a copy in `%ProgramFiles%\desktop-but-better\`, a folder
//! only administrators can write: a task that ran a file the user can write would give every program of the user silent
//! admin rights. [`request`] (unelevated, from the settings window or dbb-shell's automatic update) starts the helper's own
//! `--install` or `--uninstall` through one UAC prompt, one at a time on the machine; [`claim`] is the same in two steps, so
//! the caller can look again once it holds the claim. [`elevated`] is what that elevated run does, behind a lock of its own
//! ([`lock`]) so two approved runs never overlap. [`status`] says whether the copy exists, is registered and is the one that ships next to the settings window;
//! [`inspect`] gives the facts behind it.

use std::path::{Path, PathBuf};

use windows::{
    core::PWSTR,
    Win32::{
        System::{Com::CoTaskMemFree, SystemInformation::GetSystemDirectoryW},
        UI::Shell::{FOLDERID_ProgramFiles, SHGetKnownFolderPath, KF_FLAG_DEFAULT},
    },
};

use crate::{
    names,
    registration::Registration,
    state::{status_from, Status},
};

mod acl;
mod elevated;
mod lock;
mod request;
mod source;
mod xml;

pub use elevated::{install, uninstall};
pub use request::{claim, request, Claim, RequestError};
pub use xml::task_xml;

fn known_folder_program_files() -> Option<PathBuf> {
    // SAFETY: a plain call; the string it returns is freed with `CoTaskMemFree` after it is copied.
    unsafe {
        let p: PWSTR = SHGetKnownFolderPath(&FOLDERID_ProgramFiles, KF_FLAG_DEFAULT, None).ok()?;
        let path = p.to_string().ok().map(PathBuf::from);
        CoTaskMemFree(Some(p.0.cast()));
        path
    }
}

/// `%ProgramFiles%\desktop-but-better`, read from the system, not from an environment variable a program could set.
pub fn install_dir() -> Option<PathBuf> {
    Some(known_folder_program_files()?.join(names::INSTALL_DIR))
}

/// The installed copy of the helper.
pub fn installed_exe() -> Option<PathBuf> {
    Some(install_dir()?.join(names::HELPER_EXE))
}

/// The registration file in the install folder.
pub fn registration_path() -> Option<PathBuf> {
    Some(install_dir()?.join(names::REGISTRATION_FILE))
}

/// The registration, read from the install folder; `None` when missing or not exactly what setup writes.
pub fn read_registration() -> Option<Registration> {
    let text = std::fs::read_to_string(registration_path()?).ok()?;
    Registration::parse(&text)
}

/// `%SystemRoot%\System32`, from the system (not from an environment variable).
pub fn system_dir() -> Option<PathBuf> {
    let mut buf = vec![0u16; 260];
    // SAFETY: `buf` is a live buffer of the capacity passed.
    let n = unsafe { GetSystemDirectoryW(Some(&mut buf)) } as usize;
    (n > 0 && n < buf.len()).then(|| PathBuf::from(String::from_utf16_lossy(&buf[..n])))
}

/// Whether two files hold the same bytes: the sizes first (a different size is an answer without reading anything), the
/// bytes only when the sizes match. `None` when one cannot be read.
fn same_file_contents(a: &Path, b: &Path) -> Option<bool> {
    if std::fs::metadata(a).ok()?.len() != std::fs::metadata(b).ok()?.len() {
        return Some(false);
    }
    let (a, b) = (std::fs::read(a).ok()?, std::fs::read(b).ok()?);
    Some(a == b)
}

/// What setup left on this machine, as found.
#[derive(Clone, Debug)]
pub struct Found {
    /// The registration file, when it is there and is what setup writes.
    pub registration: Option<Registration>,
    /// The installed copy of the helper exists.
    pub installed: bool,
    /// The installed copy equals the shipped file byte for byte (`None`: one of them cannot be read).
    pub same: Option<bool>,
}

/// Reads what is installed and compares it with `shipped`, the `dbb-admin-helper.exe` next to the running program. Reads
/// both files in full when their sizes are equal: call it from a worker thread, never the UI thread.
pub fn inspect(shipped: &Path) -> Found {
    let installed = installed_exe();
    Found {
        registration: read_registration(),
        installed: installed.as_deref().is_some_and(Path::is_file),
        same: installed
            .as_deref()
            .and_then(|i| same_file_contents(i, shipped)),
    }
}

/// The helper's state for the settings window ([`inspect`]'s rules): call it from a worker thread, never the UI thread.
pub fn status(shipped: &Path) -> Status {
    let found = inspect(shipped);
    status_from(found.registration.is_some(), found.installed, found.same)
}

#[cfg(test)]
mod tests;

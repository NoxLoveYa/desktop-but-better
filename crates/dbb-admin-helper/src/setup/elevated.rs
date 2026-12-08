//! What the elevated `--install` and `--uninstall` runs do. They run once each, behind one UAC prompt, and touch only the
//! install folder and the one task. Every path comes from the system (`SHGetKnownFolderPath`, `GetSystemDirectoryW`), never
//! from an environment variable or an argument. What is copied is the running file itself, taken by [`super::source`]; the
//! folder it is copied to, and the file in it, must be changeable by administrators only ([`super::acl`]).

use std::{
    io,
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};

use super::{
    acl, install_dir, lock, registration_path,
    source::{open_running_image, Source},
    system_dir, task_xml,
};
use crate::{fsid::canonical_path, names, registration::Registration, state::exit, winproc};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Runs `schtasks.exe` from the system folder; whether it exited with 0.
fn schtasks(args: &[&str]) -> bool {
    let Some(dir) = system_dir() else {
        return false;
    };
    Command::new(dir.join("schtasks.exe"))
        .args(args)
        .creation_flags(CREATE_NO_WINDOW)
        .status()
        .is_ok_and(|s| s.success())
}

fn task_exists() -> bool {
    schtasks(&["/Query", "/TN", names::TASK_NAME])
}

/// Stops a running helper (its task instance), so its file can be replaced or removed.
fn end_task() {
    let _ = schtasks(&["/End", "/TN", names::TASK_NAME]);
}

/// Tries `op` a few times: the helper takes a moment to end after `/End`, and its file is locked until then.
fn retry_a_while(mut op: impl FnMut() -> std::io::Result<()>) -> std::io::Result<()> {
    let mut last = Ok(());
    for _ in 0..10 {
        last = op();
        if last.is_ok() {
            return last;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    last
}

/// A text as the Task Scheduler wants a task file: UTF-16LE with a byte order mark.
fn utf16_file(text: &str) -> Vec<u8> {
    let mut bytes = vec![0xFF, 0xFE];
    bytes.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
    bytes
}

/// Why the copy into the install folder did not happen.
enum CopyError {
    Io,
    /// The folder or the installed file can be changed by someone who is not an administrator.
    Unsafe,
}

impl From<io::Error> for CopyError {
    fn from(_: io::Error) -> Self {
        CopyError::Io
    }
}

/// Makes sure the install folder exists. A folder made here gets the Administrators group as its owner at once (the owner
/// can rewrite the DACL, and the token's default owner may be the user); a folder that was there before is left as it is,
/// and [`acl::check`] judges it.
fn make_dir(dir: &Path) -> Result<(), CopyError> {
    match std::fs::create_dir(dir) {
        Ok(()) => acl::set_owner_administrators(dir).map_err(|_| CopyError::Unsafe),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Ok(()),
        Err(e) => Err(e.into()),
    }
}

/// Copies the running file into the install folder, after checking the folder, and checks the installed file. The folder
/// keeps its inherited permissions (administrators write there); a folder that was there before, or whose inheritance gave
/// somebody else a write right, is refused. The install runs from the settings window's folder, never from the installed
/// file, so the copy always happens.
fn install_copy(source: &Source, dir: &Path) -> Result<PathBuf, CopyError> {
    make_dir(dir)?;
    acl::check(dir).map_err(|_| CopyError::Unsafe)?;
    let dest = dir.join(names::HELPER_EXE);
    let staged = dir.join(names::STAGED_EXE);
    match std::fs::remove_file(&staged) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e.into()),
        _ => {}
    }
    source.copy_to(&staged)?;
    retry_a_while(|| std::fs::rename(&staged, &dest))?;
    acl::check(&dest).map_err(|_| CopyError::Unsafe)?;
    Ok(dest)
}

/// After a refusal of the folder: the task of an earlier install would still run the file in it, which somebody else could
/// change, so the task and the file go (best effort; the exit code says it was not installed).
fn disarm(dir: &Path) {
    if task_exists() {
        let _ = schtasks(&["/Delete", "/TN", names::TASK_NAME, "/F"]);
    }
    for name in [names::HELPER_EXE, names::STAGED_EXE] {
        let _ = std::fs::remove_file(dir.join(name));
    }
}
/// Writes the task definition into the install folder, creates the task from it and removes the file again.
fn create_task(sid: &str, exe: &Path, dir: &Path) -> bool {
    let Some(xml) = task_xml(sid, &exe.to_string_lossy()) else {
        return false;
    };
    let file = dir.join(names::TASK_FILE);
    if std::fs::write(&file, utf16_file(&xml)).is_err() {
        return false;
    }
    let made = schtasks(&[
        "/Create",
        "/TN",
        names::TASK_NAME,
        "/XML",
        &file.to_string_lossy(),
        "/F",
    ]);
    let _ = std::fs::remove_file(&file);
    made
}

/// The elevated `--install`: `sid` is the user who asked (the settings window passes its own SID). Returns the exit code.
pub fn install(sid: &str) -> i32 {
    if !winproc::is_elevated() {
        return exit::NOT_ELEVATED;
    }
    // The task is for the user who asked; an elevation under another account (a standard user with administrator
    // credentials) would register the wrong one.
    if winproc::current_user_sid().as_deref() != Some(sid) {
        return exit::OTHER_USER;
    }
    // One elevated setup or removal at a time: before anything is read or touched, held until this function returns.
    let Some(_one_at_a_time) = lock::acquire() else {
        return exit::BUSY;
    };
    let Some(dir) = install_dir() else {
        return exit::COPY_FAILED;
    };
    // The file that really runs, locked, not the path it started from (which the user can have swapped since the prompt).
    let Ok(source) = open_running_image() else {
        return exit::SOURCE_CHANGED;
    };
    // The one client the helper will serve: the `dbb-shell.exe` that ships next to this file, named by an identification-
    // level open (the folder is the user's).
    let Some(client) = canonical_path(&source.dir.join(names::CLIENT_EXE).to_string_lossy()) else {
        return exit::NO_CLIENT;
    };
    end_task();
    if let Some(reg) = registration_path() {
        // Half done must read as "off".
        let _ = std::fs::remove_file(reg);
    }
    let exe = match install_copy(&source, &dir) {
        Ok(exe) => exe,
        Err(CopyError::Unsafe) => {
            disarm(&dir);
            return exit::UNSAFE_FOLDER;
        }
        Err(CopyError::Io) => return exit::COPY_FAILED,
    };
    if !create_task(sid, &exe, &dir) {
        return exit::TASK_FAILED;
    }
    let registration = Registration {
        client_image: client,
        sid: sid.to_string(),
    };
    let written = registration
        .to_text()
        .zip(registration_path())
        .is_some_and(|(text, path)| std::fs::write(path, text).is_ok());
    if written {
        exit::OK
    } else {
        exit::COPY_FAILED
    }
}

/// The elevated `--uninstall`: removes the task, the registration and the installed copy. Returns the exit code.
pub fn uninstall() -> i32 {
    if !winproc::is_elevated() {
        return exit::NOT_ELEVATED;
    }
    let Some(_one_at_a_time) = lock::acquire() else {
        return exit::BUSY;
    };
    let Some(dir) = install_dir() else {
        return exit::REMOVE_FAILED;
    };
    end_task();
    if task_exists() && !schtasks(&["/Delete", "/TN", names::TASK_NAME, "/F"]) {
        return exit::REMOVE_FAILED;
    }
    let remove = |name: &str| {
        let path = dir.join(name);
        retry_a_while(|| match std::fs::remove_file(&path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            other => other,
        })
    };
    let gone = [
        names::REGISTRATION_FILE,
        names::HELPER_EXE,
        names::STAGED_EXE,
        names::TASK_FILE,
    ]
    .iter()
    .all(|n| remove(n).is_ok());
    // Left alone when something else is in it.
    let _ = std::fs::remove_dir(&dir);
    if gone {
        exit::OK
    } else {
        exit::REMOVE_FAILED
    }
}

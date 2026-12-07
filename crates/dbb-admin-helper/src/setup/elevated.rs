//! What the elevated `--install` and `--uninstall` runs do. They run once each, behind one UAC prompt, and touch only the
//! install folder and the one task. Every path comes from the system (`SHGetKnownFolderPath`, `GetSystemDirectoryW`), never
//! from an environment variable or an argument.

use std::{
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};

use super::{install_dir, registration_path, system_dir, task_xml};
use crate::{names, registration::Registration, state::exit, winproc};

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

fn same_file(a: &Path, b: &Path) -> bool {
    matches!((a.canonicalize(), b.canonicalize()), (Ok(a), Ok(b)) if a == b)
}

/// Copies this program into the install folder (the folder keeps its inherited permissions: administrators write there).
fn install_copy(me: &Path, dir: &Path) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    let dest = dir.join(names::HELPER_EXE);
    if same_file(me, &dest) {
        return Ok(dest);
    }
    let staged = dir.join(format!("{}.new", names::HELPER_EXE));
    std::fs::copy(me, &staged)?;
    retry_a_while(|| std::fs::rename(&staged, &dest))?;
    Ok(dest)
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
    let (Some(me), Some(dir)) = (winproc::current_exe(), install_dir()) else {
        return exit::COPY_FAILED;
    };
    // The one client the helper will serve: the `dbb-shell.exe` that ships next to this file.
    let client = me.with_file_name(names::CLIENT_EXE);
    let Ok(client) = client.canonicalize() else {
        return exit::NO_CLIENT;
    };
    end_task();
    if let Some(reg) = registration_path() {
        // Half done must read as "off".
        let _ = std::fs::remove_file(reg);
    }
    let Ok(exe) = install_copy(&me, &dir) else {
        return exit::COPY_FAILED;
    };
    if !create_task(sid, &exe, &dir) {
        return exit::TASK_FAILED;
    }
    let registration = Registration {
        client_image: client.to_string_lossy().into_owned(),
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

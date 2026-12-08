//! What the window asks of Windows besides drawing: run `dbb.exe`, open a file or folder, pick a program.

use std::os::windows::{ffi::OsStrExt, process::CommandExt};
use std::path::{Path, PathBuf};
use std::process::Command;

use winit::event_loop::EventLoopProxy;

use crate::app::UserEvent;
use windows::{
    core::{w, PCWSTR},
    Win32::{
        Foundation::HWND,
        System::Com::{
            CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL,
            COINIT_APARTMENTTHREADED,
        },
        UI::{
            Shell::{
                FileOpenDialog, IFileOpenDialog, ShellExecuteW, FOS_FILEMUSTEXIST,
                FOS_FORCEFILESYSTEM, SIGDN_FILESYSPATH,
            },
            WindowsAndMessaging::SW_SHOWNORMAL,
        },
    },
};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// `dbb.exe` next to this program (the guard; both ship in one folder).
pub fn dbb_exe() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?.with_file_name("dbb.exe");
    exe.is_file().then_some(exe)
}

/// Exit code of `dbb --restore` when a guard runs and owns the state (`EXIT_INSTANCE_RUNNING` in `crates/dbb`).
const EXIT_INSTANCE_RUNNING: i32 = 3;

/// Exit code of `dbb --restore` when another restore holds the instance (`EXIT_RESTORE_IN_PROGRESS` in `crates/dbb`).
const EXIT_RESTORE_IN_PROGRESS: i32 = 4;

/// A job for `dbb.exe`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DbbJob {
    /// `dbb --restore`: give the Windows taskbar back.
    Restore,
    /// `dbb --autostart on|off`.
    Autostart(bool),
}

impl DbbJob {
    fn args(self) -> &'static [&'static str] {
        match self {
            DbbJob::Restore => &["--restore"],
            DbbJob::Autostart(true) => &["--autostart", "on"],
            DbbJob::Autostart(false) => &["--autostart", "off"],
        }
    }
}

/// How a run of `dbb.exe` ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DbbOutcome {
    Done,
    /// `--restore` found a running guard: it owns the taskbar, nothing was touched.
    InstanceRunning,
    /// `--restore` found another restore running: nothing was touched, try again in a moment.
    RestoreInProgress,
    /// A sentence for the status line.
    Failed(String),
}

/// The outcome of a finished `dbb.exe`: its exit code (`None` when a signal ended it) read for `job`.
fn outcome_of(job: DbbJob, code: Option<i32>) -> DbbOutcome {
    match (job, code) {
        (_, Some(0)) => DbbOutcome::Done,
        (DbbJob::Restore, Some(EXIT_INSTANCE_RUNNING)) => DbbOutcome::InstanceRunning,
        (DbbJob::Restore, Some(EXIT_RESTORE_IN_PROGRESS)) => DbbOutcome::RestoreInProgress,
        (job, code) => {
            let code = code.map_or("no exit code".to_owned(), |c| format!("exit code {c}"));
            DbbOutcome::Failed(format!("dbb {} failed ({code})", job.args().join(" ")))
        }
    }
}

/// Runs `dbb.exe` for `job`, without a console window, and waits for it. Blocks: call it from a worker.
fn run_dbb(job: DbbJob) -> DbbOutcome {
    let Some(exe) = dbb_exe() else {
        return DbbOutcome::Failed("dbb.exe was not found next to dbb-settings.exe".into());
    };
    match Command::new(&exe)
        .args(job.args())
        .creation_flags(CREATE_NO_WINDOW)
        .status()
    {
        Ok(status) => outcome_of(job, status.code()),
        Err(e) => DbbOutcome::Failed(format!("could not start dbb.exe: {e}")),
    }
}

/// Starts `dbb.exe` for `job` on a worker thread and sends [`UserEvent::Dbb`] when it ends: the window never waits for
/// a process (`dbb --restore` may wait up to 30 s for explorer). `Err` when the thread could not start.
pub fn spawn_dbb(job: DbbJob, proxy: EventLoopProxy<UserEvent>) -> std::io::Result<()> {
    std::thread::Builder::new()
        .name("dbb-run".into())
        .spawn(move || {
            let outcome = run_dbb(job);
            let _ = proxy.send_event(UserEvent::Dbb(job, outcome));
        })
        .map(|_| ())
}

/// `dbb-admin-helper.exe` next to this program (the administrator helper that ships with it).
fn admin_helper_exe() -> Option<PathBuf> {
    let exe = std::env::current_exe()
        .ok()?
        .with_file_name("dbb-admin-helper.exe");
    exe.is_file().then_some(exe)
}

/// The administrator helper as the system has it (`apps.admin_windows`): off, on, or out of date against the one that ships
/// with this program. Compares two files, so it runs on a worker ([`spawn_admin_status`]), never on the UI thread.
fn admin_helper_status() -> dbb_admin_helper::state::Status {
    dbb_admin_helper::setup::status(&admin_helper_exe().unwrap_or_default())
}

/// Reads the administrator helper's state on a worker thread and sends [`UserEvent::AdminStatus`] when it has it: the
/// window never reads the two executables itself. `Err` when the thread could not start.
pub fn spawn_admin_status(proxy: EventLoopProxy<UserEvent>) -> std::io::Result<()> {
    std::thread::Builder::new()
        .name("dbb-admin-status".into())
        .spawn(move || {
            let _ = proxy.send_event(UserEvent::AdminStatus(admin_helper_status()));
        })
        .map(|_| ())
}

/// Installs (`on`) or removes the administrator helper on a worker thread: one UAC prompt, which the window never waits
/// for; [`UserEvent::AdminHelper`] carries the result. `Err` when the thread could not start.
pub fn spawn_admin_helper(on: bool, proxy: EventLoopProxy<UserEvent>) -> std::io::Result<()> {
    std::thread::Builder::new()
        .name("dbb-admin-setup".into())
        .spawn(move || {
            let result = match admin_helper_exe() {
                Some(exe) => dbb_admin_helper::setup::request(&exe, on).map_err(|e| e.to_string()),
                None => Err("dbb-admin-helper.exe was not found next to dbb-settings.exe".into()),
            };
            let _ = proxy.send_event(UserEvent::AdminHelper(on, result));
        })
        .map(|_| ())
}

/// Opens a file in its default program or a folder in Explorer.
pub fn open_path(path: &Path) -> Result<(), String> {
    let wide: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    // SAFETY: `wide` is NUL-terminated and outlives the call; the other arguments are literals or null.
    let result = unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            PCWSTR(wide.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    // ShellExecuteW returns a value above 32 on success.
    if result.0 as usize > 32 {
        Ok(())
    } else {
        Err(format!("could not open {}", path.display()))
    }
}

/// The file picker: one file, which must exist; shortcuts come back as their target. Blocks until the user answers, so
/// call it from a thread of its own. `owner` is a window handle as a number (0: none). `None` when cancelled or the
/// dialog could not be made.
pub fn pick_program(owner: isize) -> Option<PathBuf> {
    // SAFETY: COM is initialised and released on this thread around the calls; the path string the dialog returns is
    // freed with `CoTaskMemFree` after it is copied.
    unsafe {
        let init = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let picked = (|| {
            let dialog: IFileOpenDialog =
                CoCreateInstance(&FileOpenDialog, None, CLSCTX_ALL).ok()?;
            let options = dialog.GetOptions().ok()?;
            dialog
                .SetOptions(options | FOS_FILEMUSTEXIST | FOS_FORCEFILESYSTEM)
                .ok()?;
            dialog.SetTitle(w!("Pin an app to the dock")).ok()?;
            let owner = (owner != 0).then_some(HWND(owner as *mut std::ffi::c_void));
            dialog.Show(owner).ok()?; // an error here is also "cancelled"
            let item = dialog.GetResult().ok()?;
            let name = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
            let path = name.to_string().ok();
            CoTaskMemFree(Some(name.0 as *const _));
            path.map(PathBuf::from)
        })();
        if init.is_ok() {
            CoUninitialize();
        }
        picked
    }
}

/// `CREDITS.md`, looked for in the folder of the program and up to three folders above it (a build in `target\debug`
/// finds the one in the repository).
pub fn find_credits() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    exe.ancestors()
        .skip(1)
        .take(4)
        .map(|d| d.join("CREDITS.md"))
        .find(|p| p.is_file())
}

#[cfg(test)]
mod tests;

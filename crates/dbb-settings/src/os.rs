//! What the window asks of Windows besides drawing: run `dbb.exe`, open a file or folder, pick a program.

use std::os::windows::{ffi::OsStrExt, process::CommandExt};
use std::path::{Path, PathBuf};
use std::process::Command;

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

/// Runs `dbb.exe` with `args`, without a console window, and waits for it. `Err` is a sentence for the status line.
pub fn run_dbb(args: &[&str]) -> Result<(), String> {
    let exe = dbb_exe().ok_or("dbb.exe was not found next to dbb-settings.exe")?;
    let status = Command::new(&exe)
        .args(args)
        .creation_flags(CREATE_NO_WINDOW)
        .status()
        .map_err(|e| format!("could not start dbb.exe: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("dbb {} failed ({status})", args.join(" ")))
    }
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

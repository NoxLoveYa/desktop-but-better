//! Asking for the setup: the unelevated side. One `ShellExecuteExW` with the `runas` verb starts the helper's own
//! `--install` or `--uninstall`, which shows one UAC prompt; this waits for the run (as long as it takes: the caller keeps its
//! "busy" state until this returns) and reads its exit code. Blocks: call it from a worker thread.

use std::path::Path;

use windows::{
    core::{w, HSTRING, PCWSTR},
    Win32::{
        Foundation::{ERROR_CANCELLED, WAIT_OBJECT_0},
        System::Threading::{GetExitCodeProcess, WaitForSingleObject, INFINITE},
        UI::{
            Shell::{
                ShellExecuteExW, SEE_MASK_FLAG_NO_UI, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW,
            },
            WindowsAndMessaging::SW_HIDE,
        },
    },
};

use super::system_dir;
use crate::{
    state::{exit, message_for_exit},
    winproc::{self, Handle},
};

/// Runs `helper --install --sid <this user>` (`on`) or `helper --uninstall` elevated and waits. `helper` is the
/// `dbb-admin-helper.exe` that ships next to the running program. `Ok` when the run exited 0.
pub fn request(helper: &Path, on: bool) -> Result<(), String> {
    let args = if on {
        let sid = winproc::current_user_sid().ok_or("could not read your user")?;
        format!("--install --sid {sid}")
    } else {
        "--uninstall".to_string()
    };
    // The elevated process starts in the system folder, not in whatever folder this program was started in.
    let system = system_dir().ok_or("could not find the Windows folder")?;
    let (file, params, start_in) = (
        HSTRING::from(helper.as_os_str()),
        HSTRING::from(args),
        HSTRING::from(system.as_os_str()),
    );
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_FLAG_NO_UI,
        lpVerb: w!("runas"),
        lpFile: PCWSTR(file.as_ptr()),
        lpParameters: PCWSTR(params.as_ptr()),
        lpDirectory: PCWSTR(start_in.as_ptr()),
        nShow: SW_HIDE.0,
        ..Default::default()
    };
    // SAFETY: `info` and the strings it points at live across the call.
    if let Err(e) = unsafe { ShellExecuteExW(&mut info) } {
        return Err(if e.code() == ERROR_CANCELLED.to_hresult() {
            "The administrator prompt was cancelled.".into()
        } else {
            format!("Could not ask for administrator rights: {e}")
        });
    }
    let process = Handle(info.hProcess);
    // SAFETY: a plain wait on the process handle we own. No time limit: the user may leave the prompt open, and giving up
    // would let a second request start while the first one is still running elevated.
    if unsafe { WaitForSingleObject(process.raw(), INFINITE) } != WAIT_OBJECT_0 {
        return Err("The helper's setup could not be waited for.".into());
    }
    let mut code = 0u32;
    // SAFETY: `code` is a live local.
    unsafe { GetExitCodeProcess(process.raw(), &mut code) }
        .map_err(|e| format!("Could not read the helper's result: {e}"))?;
    match code as i32 {
        exit::OK => Ok(()),
        other => Err(message_for_exit(other, on)),
    }
}

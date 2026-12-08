//! Asking for the setup: the unelevated side. One `ShellExecuteExW` with the `runas` verb starts the helper's own
//! `--install` or `--uninstall`, which shows one UAC prompt; this waits for the run (as long as it takes: the caller keeps its
//! "busy" state until this returns) and reads its exit code. Blocks: call it from a worker thread.
//!
//! Two programs ask: the settings window (its toggle) and dbb-shell (the automatic update of an outdated helper). Only one
//! request runs at a time on the machine for this user: a named mutex, held for the length of the request, says so.

use std::{fmt, path::Path};

use windows::{
    core::{w, HSTRING, PCWSTR},
    Win32::{
        Foundation::{GetLastError, ERROR_ALREADY_EXISTS, ERROR_CANCELLED, WAIT_OBJECT_0},
        System::Threading::{CreateMutexW, GetExitCodeProcess, WaitForSingleObject, INFINITE},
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

/// Why a request did not end well.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RequestError {
    /// Another request (from this program or the other one) is in its prompt: nothing was started.
    Busy,
    /// The elevated run ended with [`exit::BUSY`]: it could not take the machine-wide setup lock ([`super::lock`]), because
    /// another run held it for 30 s or because another account holds the name (the open is refused at once). Nothing was
    /// changed.
    SetupBusy,
    /// The UAC prompt was dismissed.
    Cancelled,
    /// Anything else, in a sentence for the user.
    Failed(String),
}

impl fmt::Display for RequestError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Busy => f.write_str(
                "dbb is already showing an administrator prompt for the admin helper.",
            ),
            Self::SetupBusy => f.write_str(
                "The admin helper's setup is locked by another program or another run; try again later.",
            ),
            Self::Cancelled => f.write_str("The administrator prompt was cancelled."),
            Self::Failed(text) => f.write_str(text),
        }
    }
}

/// The one request of this session, held: nothing else of this user's session starts a prompt while it lives.
#[derive(Debug)]
pub struct Claim {
    _held: Handle,
}

/// Claims the one request: a mutex in the session's namespace that exists as long as the claim does (an existing one is
/// somebody's request in the prompt; a process that ends takes its handle with it, so a claim cannot outlive its program.
/// The elevated run it started can, which is why that run takes a lock of its own, [`super::lock`]). A program of the same
/// session can hold the mutex and so block every request: denial only.
pub fn claim() -> Result<Claim, RequestError> {
    claim_named(w!("Local\\desktop-but-better.admin-helper-request"))
}

fn claim_named(name: PCWSTR) -> Result<Claim, RequestError> {
    // SAFETY: plain calls; `GetLastError` is read right after the create, on the same thread.
    unsafe {
        let mutex = CreateMutexW(None, false, name)
            .map_err(|e| RequestError::Failed(format!("Could not start a request: {e}")))?;
        let mutex = Handle(mutex);
        if GetLastError() == ERROR_ALREADY_EXISTS {
            return Err(RequestError::Busy);
        }
        Ok(Claim { _held: mutex })
    }
}

/// Runs `helper --install --sid <this user>` (`on`) or `helper --uninstall` elevated and waits. `helper` is the
/// `dbb-admin-helper.exe` that ships next to the running program. `Ok` when the run exited 0.
pub fn request(helper: &Path, on: bool) -> Result<(), RequestError> {
    claim()?.request(helper, on)
}

impl Claim {
    /// [`request`] while holding the claim: the caller looks at what it needs between [`claim`] and this, and drops the
    /// claim to start nothing.
    pub fn request(self, helper: &Path, on: bool) -> Result<(), RequestError> {
        run_elevated(helper, on)
    }
}

fn run_elevated(helper: &Path, on: bool) -> Result<(), RequestError> {
    let args = if on {
        let sid = winproc::current_user_sid()
            .ok_or_else(|| RequestError::Failed("could not read your user".into()))?;
        format!("--install --sid {sid}")
    } else {
        "--uninstall".to_string()
    };
    // The elevated process starts in the system folder, not in whatever folder this program was started in.
    let system = system_dir()
        .ok_or_else(|| RequestError::Failed("could not find the Windows folder".into()))?;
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
            RequestError::Cancelled
        } else {
            RequestError::Failed(format!("Could not ask for administrator rights: {e}"))
        });
    }
    let process = Handle(info.hProcess);
    // SAFETY: a plain wait on the process handle we own. No time limit: the user may leave the prompt open, and giving up
    // would let a second request start while the first one is still running elevated.
    if unsafe { WaitForSingleObject(process.raw(), INFINITE) } != WAIT_OBJECT_0 {
        return Err(RequestError::Failed(
            "The helper's setup could not be waited for.".into(),
        ));
    }
    let mut code = 0u32;
    // SAFETY: `code` is a live local.
    unsafe { GetExitCodeProcess(process.raw(), &mut code) }
        .map_err(|e| RequestError::Failed(format!("Could not read the helper's result: {e}")))?;
    result_of_exit(code as i32, on)
}

/// What the exit code of the elevated run means.
fn result_of_exit(code: i32, on: bool) -> Result<(), RequestError> {
    match code {
        exit::OK => Ok(()),
        // The setup lock was not ours (another run, or another account holds the name): nothing was changed.
        exit::BUSY => Err(RequestError::SetupBusy),
        other => Err(RequestError::Failed(message_for_exit(other, on))),
    }
}

#[cfg(test)]
mod tests;

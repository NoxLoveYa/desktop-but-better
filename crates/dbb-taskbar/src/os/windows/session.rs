//! The ways the process ends that do not come through the message loop's own `WM_CLOSE`: the console control handler,
//! `WM_ENDSESSION` and the panic hook's emergency restore (docs/taskbar-hide-restore.md 6.5, 9.3). Build step 7.
//!
//! These run on other threads or inside the window procedure while the context may be busy, so they use only the
//! atomics of [`crate::guarantees::SHARED`], a fresh [`WinShell`] and the state file store.

use super::{wnd, WinShell};
use crate::guarantees::{ctrl_closes, CONSOLE_RESTORE_WAIT_MS, END_SESSION_WAIT_MS, SHARED};
use crate::sweep::{self, EndSession, FileStore, Identity};
use ::windows::core::BOOL;
use ::windows::Win32::Foundation::{HANDLE, LPARAM, WPARAM};
use ::windows::Win32::System::Console::SetConsoleCtrlHandler;
use ::windows::Win32::System::Threading::{CreateEventW, SetEvent, WaitForSingleObject};
use ::windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_CLOSE};
use std::ffi::c_void;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::mpsc;
use std::time::Duration;

/// The "restored" event of 6.5: signaled by the main thread when its shutdown (restore included) is over. Created once;
/// it lives until the process exits, because the console handler thread may still wait on it.
static RESTORED_EVENT: AtomicIsize = AtomicIsize::new(0);

/// Creates the "restored" event and installs the console control handler. Not fatal on failure: the other paths (watchdog,
/// state file) still cover the process. Release builds have no console and never see these events; installing the
/// handler there costs nothing.
pub fn install() {
    // SAFETY: plain calls; the handler is an `extern "system"` function that never unwinds.
    unsafe {
        match CreateEventW(None, true, false, None) {
            Ok(h) => RESTORED_EVENT.store(h.0 as isize, Ordering::Release),
            Err(e) => log::warn!("CreateEventW(restored) failed ({e}): the console handler will not wait for the restore"),
        }
        if let Err(e) = SetConsoleCtrlHandler(Some(ctrl_handler), true) {
            log::warn!("SetConsoleCtrlHandler failed: {e}");
        }
    }
}

/// The main thread's shutdown is over (restore done or not needed): lets a waiting console handler return.
pub fn signal_restored() {
    let h = RESTORED_EVENT.load(Ordering::Acquire);
    if h != 0 {
        // SAFETY: the event handle is created by `install` and never closed.
        let _ = unsafe { SetEvent(HANDLE(h as *mut c_void)) };
    }
}

/// Runs on a new system thread (6.5). Ctrl+C, Ctrl+Break and console close post `WM_CLOSE` to the hidden window and wait
/// up to 4 s for the main thread's restore; then return TRUE so the default handler does not end the process first.
unsafe extern "system" fn ctrl_handler(ctrl_type: u32) -> BOOL {
    if !ctrl_closes(ctrl_type) {
        return false.into();
    }
    let hwnd = SHARED.hwnd();
    if hwnd == 0 {
        return false.into(); // no window: nothing was changed, the default handler may end the process
    }
    log::info!("console control event {ctrl_type}: closing");
    // SAFETY: plain call; the window belongs to the main thread, which pumps its queue.
    if unsafe { PostMessageW(Some(wnd::hwnd(hwnd)), WM_CLOSE, WPARAM(0), LPARAM(0)) }.is_err() {
        return false.into();
    }
    let event = RESTORED_EVENT.load(Ordering::Acquire);
    if event != 0 {
        // SAFETY: the event handle lives for the process.
        let _ =
            unsafe { WaitForSingleObject(HANDLE(event as *mut c_void), CONSOLE_RESTORE_WAIT_MS) };
    }
    true.into()
}

/// `WM_ENDSESSION` with `wParam = TRUE` (6.5), on the window procedure's thread. The session ends as soon as this
/// returns, so the work is finished here. The app-bar part of the restore runs on a short-lived worker (explorer may be
/// shutting down and `SHAppBarMessage` is a synchronous call into it); we wait at most 1000 ms. Windows are not shown
/// at logoff, but they are for a Restart Manager close (`close_app`): the session goes on, so the taskbar windows are
/// shown first (`ShowWindowAsync` only). The state file goes only when a second `ABM_GETSTATE` confirmed the value,
/// otherwise 6.6 applies at the next run. Then the loop is asked to end (`WM_CLOSE`): the shutdown there unhooks and
/// finds the restore already done (and shows the windows once more if this path did not).
///
/// The hook is not removed first: this thread does not pump messages while it waits, so no callback can run.
pub fn end_session(close_app: bool) {
    if let Some(restore) = SHARED.restore_autohide() {
        if SHARED.claim_restore() {
            run_end_session_worker(restore, close_app);
        }
    }
    post_close();
}

fn run_end_session_worker(restore: bool, close_app: bool) {
    let (tx, rx) = mpsc::channel();
    let spawned = std::thread::Builder::new().name("dbb-end-session".into()).spawn(move || {
        let pid = std::process::id();
        let me = super::process_created(pid).map(|created| Identity { pid, created });
        if me.is_none() {
            log::warn!("end session: cannot read this process's creation time; an existing state file counts as owner unknown and stays");
        }
        let result = match FileStore::default_location() {
            Some(store) => sweep::end_session_job(&mut WinShell::new(), &store, me, restore, close_app),
            None => Err(crate::Error::StateFile("LOCALAPPDATA is not set".into())),
        };
        let _ = tx.send(result);
    });
    if let Err(e) = spawned {
        log::error!("end session: cannot start the worker ({e}); state file kept");
        if gives_claim_back(close_app, Some(None)) {
            SHARED.release_restore();
        }
        return;
    }
    let outcome = rx.recv_timeout(Duration::from_millis(END_SESSION_WAIT_MS));
    match &outcome {
        Ok(Ok(EndSession::Restored(r))) if r.confirmed => {
            log::info!(
                "end session: restored auto-hide {}, state file deleted",
                on_off(r.target)
            )
        }
        Ok(Ok(EndSession::RestoredFileKept(r))) if r.confirmed => {
            log::info!(
                "end session: restored auto-hide {}, state file kept (owner unknown)",
                on_off(r.target)
            )
        }
        Ok(Ok(EndSession::Restored(r) | EndSession::RestoredFileKept(r))) => {
            log::warn!(
                "end session: auto-hide {} not confirmed; state file kept",
                on_off(r.target)
            )
        }
        Ok(Ok(EndSession::Skipped(claim))) => {
            log::info!("end session: the state file is {claim:?}; nothing to restore")
        }
        Ok(Err(e)) => log::warn!("end session: {e}"),
        Err(_) => {
            log::warn!("end session: no answer within {END_SESSION_WAIT_MS} ms; state file kept")
        }
    }
    // After a timeout the worker may still be inside a call: its claim stays, the main thread must not race it.
    let finished = outcome.as_ref().ok().map(|r| r.as_ref().ok());
    if gives_claim_back(close_app, finished) {
        SHARED.release_restore();
    }
}

/// A Restart Manager close (`close_app`) leaves the session running, so the main thread's restore (after `post_close`)
/// should retry with its own timeouts when the worker finished without confirming the value. `finished`: `None` when the
/// worker timed out (never give the claim back: it may still be sending), `Some(None)` when it failed or never ran,
/// `Some(Some(done))` when it returned. A worker that skipped (the file is gone or another's) is done.
fn gives_claim_back(close_app: bool, finished: Option<Option<&EndSession>>) -> bool {
    close_app
        && match finished {
            None => false,
            Some(None) => true,
            Some(Some(EndSession::Restored(r) | EndSession::RestoredFileKept(r))) => !r.confirmed,
            Some(Some(EndSession::Skipped(_))) => false,
        }
}

fn on_off(v: bool) -> &'static str {
    if v {
        "on"
    } else {
        "off"
    }
}

fn post_close() {
    let hwnd = SHARED.hwnd();
    if hwnd != 0 {
        // SAFETY: plain call on our own window.
        let _ = unsafe { PostMessageW(Some(wnd::hwnd(hwnd)), WM_CLOSE, WPARAM(0), LPARAM(0)) };
    }
}

/// The panic hook's restore (6.5): only when the watchdog is not alive (it restores after the abort otherwise), only
/// after the guard wrote its first state file, and only once per process. Uses the value in the atomics and a fresh
/// enumeration, never the thread-local context (the panic may have happened while it was borrowed).
pub fn emergency_restore(why: &str) {
    if SHARED.watchdog_alive() {
        log::error!("{why}: the watchdog is alive and restores when this process ends");
        return;
    }
    let Some(restore) = SHARED.restore_autohide() else {
        return;
    };
    if !SHARED.claim_restore() {
        return;
    }
    let Some(store) = FileStore::default_location() else {
        return;
    };
    log::error!("{why}: no watchdog; restoring in-process");
    let report = sweep::restore_taskbars(&mut WinShell::new(), Some(restore));
    if report.complete() {
        let _ = crate::sweep::StateStore::delete(&store);
    } else {
        log::error!("{why}: restore incomplete; state file kept ({report:?})");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sweep::{AppBarRestore, StateClaim};

    fn done(confirmed: bool) -> EndSession {
        EndSession::Restored(AppBarRestore {
            target: false,
            confirmed,
        })
    }

    #[test]
    fn a_restart_manager_close_gives_the_claim_back_unless_the_worker_confirmed_or_timed_out() {
        // Failed (Ok(Err)) or never ran: the main thread's restore retries.
        assert!(gives_claim_back(true, Some(None)));
        // Returned, not confirmed.
        assert!(gives_claim_back(true, Some(Some(&done(false)))));
        let kept = EndSession::RestoredFileKept(AppBarRestore {
            target: false,
            confirmed: false,
        });
        assert!(gives_claim_back(true, Some(Some(&kept))));
        // Confirmed, or skipped because the file is not ours: done.
        assert!(!gives_claim_back(true, Some(Some(&done(true)))));
        assert!(!gives_claim_back(
            true,
            Some(Some(&EndSession::Skipped(StateClaim::Gone)))
        ));
        assert!(!gives_claim_back(
            true,
            Some(Some(&EndSession::Skipped(StateClaim::Other)))
        ));
        // A timeout: the worker may still be inside SHAppBarMessage.
        assert!(!gives_claim_back(true, None));
        // A real logoff: the process ends, nothing to retry.
        assert!(!gives_claim_back(false, Some(None)));
        assert!(!gives_claim_back(false, Some(Some(&done(false)))));
    }
}

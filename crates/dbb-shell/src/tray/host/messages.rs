//! The waits on the processes of the icons and the window procedure of the host.

use std::ffi::c_void;
use std::sync::atomic::Ordering;

use dbb_win::tray::policy;
use windows::Win32::Foundation::{
    CloseHandle, HANDLE, HWND, INVALID_HANDLE_VALUE, LPARAM, LRESULT, WPARAM,
};
use windows::Win32::System::Threading::{
    OpenProcess, RegisterWaitForSingleObject, UnregisterWaitEx, PROCESS_SYNCHRONIZE,
    WORKER_THREAD_FLAGS,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, DestroyWindow, KillTimer, PostMessageW, PostQuitMessage, SetWindowPos,
    SWP_ASYNCWINDOWPOS, SWP_NOACTIVATE, SWP_NOOWNERZORDER, SWP_NOZORDER, WM_CLOSE, WM_DESTROY,
    WM_ENDSESSION, WM_QUERYENDSESSION, WM_TIMER,
};

use super::explorer::{on_restart_timer, on_taskbar_created, raise_if_needed};
use super::forward::{calls, forward, on_copydata, Payload};
use super::observe;
use super::{
    bump, end_session, guarded, hwnd_of, process_has_ended, with_state, Watch, HOST_HWND,
    MAX_WATCHES, ORDER_ARMED, RAISE_ARMED, SNAPSHOT_ARMED, TASKBAR_CREATED_MSG, TIMER_ORDER,
    TIMER_RAISE, TIMER_RESTART, TIMER_RESTORE, TIMER_SETTLE, TIMER_SNAPSHOT, WM_APP_PROCESS_EXIT,
};
use super::{restore, settle};
// --- apps that end -------------------------------------------------------------------------------------------------------

/// Waits on `pid` (once): when it ends, `WM_APP_PROCESS_EXIT` comes to our window and its icons go. A process that cannot
/// be opened (an elevated app) is not waited on; its icons go when their window does (`IsWindow`, on the UI's next read).
pub(super) fn watch_process(pid: u32) {
    let ours = HOST_HWND.load(Ordering::Acquire);
    if ours == 0
        || with_state(|s| s.watches.contains_key(&pid) || s.watches.len() >= MAX_WATCHES)
            != Some(false)
    {
        return;
    }
    // SAFETY: a plain call; the handle is closed in `end_watch`.
    let Ok(process) = (unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, pid) }) else {
        return;
    };
    let mut wait = HANDLE::default();
    // SAFETY: the callback is a plain function that only posts a message; the context is the pid by value.
    let registered = unsafe {
        RegisterWaitForSingleObject(
            &mut wait,
            process,
            Some(on_process_exit),
            Some(pid as usize as *const c_void),
            u32::MAX,
            WORKER_THREAD_FLAGS(0x0000_0008),
        )
    };
    match registered {
        Ok(()) => {
            // `with_state` does nothing when the state is borrowed (a message sent to us) or gone: a watch that was
            // not stored is ended here, or its wait and the process handle would stay open for good.
            let mut watch = Some(Watch { process, wait });
            let replaced =
                with_state(|s| watch.take().and_then(|w| s.watches.insert(pid, w))).flatten();
            for w in replaced.into_iter().chain(watch) {
                end_watch(w, false);
            }
        }
        Err(e) => {
            log::debug!("tray host: no wait on process {pid}: {e}");
            // SAFETY: opened above and not used again.
            let _ = unsafe { CloseHandle(process) };
        }
    }
}

/// The model has no icon of `pid` any more: its wait is not needed.
pub(super) fn unwatch_process(pid: u32) {
    if let Some(w) = with_state(|s| s.watches.remove(&pid)).flatten() {
        end_watch(w, false);
    }
}

/// Runs on a thread-pool thread when a watched process ended.
unsafe extern "system" fn on_process_exit(ctx: *mut c_void, _timed_out: bool) {
    let pid = ctx as usize;
    guarded("a process wait", (), || {
        let ours = HOST_HWND.load(Ordering::Acquire);
        if ours != 0 {
            // SAFETY: a plain post; a window that is gone fails harmlessly.
            let _ = unsafe {
                PostMessageW(
                    Some(hwnd_of(ours)),
                    WM_APP_PROCESS_EXIT,
                    WPARAM(pid),
                    LPARAM(0),
                )
            };
        }
    });
}

/// Releases a wait and the process handle. `blocking`: wait for a callback that may be running (the host ends).
pub(super) fn end_watch(w: Watch, blocking: bool) {
    // SAFETY: the handles came from `RegisterWaitForSingleObject` and `OpenProcess` and are released once.
    unsafe {
        let _ = UnregisterWaitEx(
            w.wait,
            if blocking {
                Some(INVALID_HANDLE_VALUE)
            } else {
                None
            },
        );
        let _ = CloseHandle(w.process);
    }
}

/// `WM_APP_PROCESS_EXIT` for `pid`: believed only when we wait on that process and its handle is signalled. Any process can
/// post the message; none can end another's icons with it.
fn on_process_ended(pid: u32) {
    let real = with_state(|s| {
        s.watches
            .get(&pid)
            .is_some_and(|w| process_has_ended(w.process))
    })
    .unwrap_or(false);
    if !real {
        bump(|c| &c.false_process_exit);
        log::debug!("tray host: a message said process {pid} ended; it is not one we wait on, or it still runs");
        return;
    }
    if let Some(w) = with_state(|s| s.watches.remove(&pid)).flatten() {
        end_watch(w, false);
    }
    if crate::tray::remove_pid(pid) {
        crate::msgs::post_tray();
    }
}

// --- the procedure ---------------------------------------------------------------------------------------------------------

/// Forward a message other than `WM_COPYDATA` when the policy says it is addressed to the taskbar. What is not window
/// housekeeping (the private range, registered messages, commands) is written to the log, rate limited: it shows what an app
/// sends to "the taskbar" that nobody here knew about.
fn on_other(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let forwarded = policy::should_forward(msg);
    if policy::is_interesting(msg) {
        calls::log_message(msg, wp.0, lp.0, forwarded);
    }
    if !forwarded {
        // SAFETY: default handling of a message of our own window.
        return unsafe { DefWindowProcW(h, msg, wp, lp) };
    }
    forward(msg, wp, lp, Payload::Other).unwrap_or(LRESULT(0))
}

/// The rectangle our window last got, with the window it was for (a new host has a new window, which starts at 1 x 1).
static LAST_RECT: std::sync::Mutex<Option<(isize, WindowRect)>> = std::sync::Mutex::new(None);

/// `left, top, right, bottom`.
type WindowRect = (i32, i32, i32, i32);

/// Gives our window the rectangle `r` (`left, top, right, bottom`): apps that look "the taskbar" up with `FindWindow` read its
/// rectangle to learn on which edge and monitor it is and where to open their menu, so it is the strip of the bar the user
/// works with (`tray::rects::strip`). The window is never shown. Asynchronous (`SWP_ASYNCWINDOWPOS`): the UI's call never waits
/// for this thread; nothing is done when the window already has `r`. `true` when a change was asked for.
pub fn set_window_rect(r: WindowRect) -> bool {
    let ours = HOST_HWND.load(Ordering::Acquire);
    if ours == 0 || r.2 <= r.0 || r.3 <= r.1 {
        return false;
    }
    {
        let mut last = LAST_RECT.lock().unwrap_or_else(|p| p.into_inner());
        if *last == Some((ours, r)) {
            return false;
        }
        *last = Some((ours, r));
    }
    // SAFETY: a plain call on our own window; asynchronous, so it never waits for the thread that owns it. No z-order change
    // (the raise logic owns that), no activation.
    unsafe {
        SetWindowPos(
            hwnd_of(ours),
            None,
            r.0,
            r.1,
            r.2 - r.0,
            r.3 - r.1,
            SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_ASYNCWINDOWPOS,
        )
    }
    .is_ok()
}

/// Tests: a message that makes the procedure panic (the host must end cleanly, not abort the process).
#[cfg(test)]
pub(super) const WM_APP_TEST_PANIC: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 99;

/// Tests: the end of the start's re-add window, which an isolated host has no broadcast to reach, and the whole pass at once
/// (`restore::run_all`).
#[cfg(test)]
pub(super) const WM_APP_TEST_RESTORE: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 98;

/// Tests: the same, but only the first step runs; the others come by the pass's own timer (`restore::run_first`).
#[cfg(test)]
pub(super) const WM_APP_TEST_RESTORE_FIRST: u32 =
    windows::Win32::UI::WindowsAndMessaging::WM_APP + 97;

/// Tests: the host takes the receiver in `observe::TEST_RX` as the queue the observer fills.
#[cfg(test)]
pub(super) const WM_APP_TEST_OBSERVED_RX: u32 =
    windows::Win32::UI::WindowsAndMessaging::WM_APP + 96;

pub(super) unsafe extern "system" fn wndproc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // A panic must not unwind out of a window procedure. The message gets 0 and the host ends (`guarded`).
    guarded("the window procedure", LRESULT(0), || {
        handle_message(h, msg, wp, lp)
    })
}

fn handle_message(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        #[cfg(test)]
        WM_APP_TEST_PANIC => panic!("a test panic in the window procedure"),
        #[cfg(test)]
        WM_APP_TEST_RESTORE => {
            restore::run_all();
            LRESULT(0)
        }
        #[cfg(test)]
        WM_APP_TEST_OBSERVED_RX => {
            observe::take_test_rx();
            LRESULT(0)
        }
        #[cfg(test)]
        WM_APP_TEST_RESTORE_FIRST => {
            restore::run_first();
            LRESULT(0)
        }
        policy::WM_COPYDATA => on_copydata(wp, lp),
        // The observer queued calls explorer received (anyone can post this: it only makes us look at the queue).
        observe::WM_APP_OBSERVED => {
            observe::on_observed();
            LRESULT(0)
        }
        WM_APP_PROCESS_EXIT => {
            on_process_ended(wp.0 as u32);
            LRESULT(0)
        }
        WM_TIMER => {
            // SAFETY: the timers were created for this window.
            unsafe { KillTimer(Some(h), wp.0).ok() };
            match wp.0 {
                TIMER_RAISE => {
                    RAISE_ARMED.store(false, Ordering::Release);
                    raise_if_needed();
                }
                TIMER_SETTLE => settle::on_timer(),
                TIMER_RESTART => on_restart_timer(),
                TIMER_ORDER => {
                    ORDER_ARMED.store(false, Ordering::Release);
                    crate::tray::save_order();
                }
                TIMER_SNAPSHOT => {
                    SNAPSHOT_ARMED.store(false, Ordering::Release);
                    crate::tray::saved::save_snapshot(false);
                }
                TIMER_RESTORE => restore::on_timer(),
                _ => {}
            }
            LRESULT(0)
        }
        // A close sent to "the taskbar" by another program (an Exit-Explorer helper, a window closer) is for explorer's taskbar,
        // not for us: a host that obeyed it would be gone while the setting is on. Only our own stop ends the loop.
        WM_CLOSE => {
            bump(|c| &c.foreign_close);
            forward(msg, wp, lp, Payload::Other).unwrap_or(LRESULT(0))
        }
        WM_DESTROY => {
            // SAFETY: ends the message loop of this thread.
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        WM_QUERYENDSESSION => {
            with_state(|s| s.ending = true);
            LRESULT(1)
        }
        WM_ENDSESSION => {
            // The system asks first (`WM_QUERYENDSESSION`); a bare `WM_ENDSESSION` from another program is not the session ending,
            // and a cancelled end (`wParam` 0) takes the question back.
            if with_state(|s| end_session(&mut s.ending, wp.0 != 0)) == Some(true) {
                // SAFETY: closes our own window on its own thread.
                unsafe { DestroyWindow(h).ok() };
            }
            LRESULT(0)
        }
        m if m != 0 && m == TASKBAR_CREATED_MSG.load(Ordering::Acquire) => on_taskbar_created(h),
        _ => on_other(h, msg, wp, lp),
    }
}

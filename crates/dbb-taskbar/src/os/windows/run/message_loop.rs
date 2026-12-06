//! The wait set, the `MsgWaitForMultipleObjectsEx` loop, `run`, `teardown` and `request_quit`.

use super::super::proc::{self, Acquire};
use super::super::{restore_running, session, ui, version, wnd};
use super::dispatch::{dispatch, run_deferred};
use super::window::{allow_messages, create_window, register_message};
use super::{Ctx, CLASS_NAME, CTX, EXIT_ERROR, HIDDEN_HWND, TASKBAR_CREATED, UI_IDS};
use crate::events::{classify_wake, Event, Wake};
use crate::guarantees::{floor_gate, SHARED};
use crate::supervise::{
    UiMessageIds, MSG_APPBAR_ADD, MSG_APPBAR_CHANGED, MSG_APPBAR_DEL, MSG_QUIT_ALL,
    MSG_REVEAL_TASKBAR, MSG_TRAY_HOSTING, MSG_UI_READY,
};
use crate::{Config, Error, Result};
use ::windows::core::{w, PCWSTR};
use ::windows::Win32::Foundation::{HANDLE, LPARAM, WAIT_FAILED, WAIT_OBJECT_0, WPARAM};
use ::windows::Win32::System::Threading::INFINITE;
use ::windows::Win32::UI::WindowsAndMessaging::{
    DestroyWindow, DispatchMessageW, FindWindowW, MsgWaitForMultipleObjectsEx, PeekMessageW,
    PostMessageW, RegisterWindowMessageW, MSG, MWMO_INPUTAVAILABLE, PM_REMOVE, QS_ALLINPUT,
    WM_CLOSE, WM_QUIT,
};

/// The wait set, in the order [`classify_wake`] expects: `[shell?, watchdog?, ui?]` (5.4 C, shell-design 3.3).
fn wait_handles() -> ([HANDLE; 3], usize, [bool; 3]) {
    let mut set = [HANDLE::default(); 3];
    let (mut n, mut has) = (0, [false; 3]);
    CTX.with(|c| {
        if let Some(ctx) = c.try_borrow().ok().as_deref().and_then(Option::as_ref) {
            let handles = [
                ctx.shell_proc.map(|(_, h)| h),
                ctx.watchdog,
                ctx.ui.as_ref().map(ui::UiChild::handle),
            ];
            for (i, h) in handles.into_iter().enumerate() {
                if let Some(h) = h {
                    set[n] = h;
                    n += 1;
                    has[i] = true;
                }
            }
        }
    });
    (set, n, has)
}

/// Sleep in the kernel until a message or the shell, watchdog or UI process handle arrives (5.4 C): no timeout, no
/// polling.
fn wait() -> Result<Wake> {
    let (set, n, has) = wait_handles();
    let handles = (n > 0).then(|| &set[..n]);
    // SAFETY: `set` outlives the call and its first `n` entries are valid handles; `MWMO_INPUTAVAILABLE` returns for
    // input that was already in the queue.
    let r =
        unsafe { MsgWaitForMultipleObjectsEx(handles, INFINITE, QS_ALLINPUT, MWMO_INPUTAVAILABLE) };
    if r == WAIT_FAILED {
        return Err(Error::Os {
            code: ::windows::core::Error::from_thread().code().0,
            op: "MsgWaitForMultipleObjectsEx",
        });
    }
    r.0.checked_sub(WAIT_OBJECT_0.0)
        .and_then(|i| classify_wake(has, i))
        .ok_or(Error::Os {
            code: r.0 as i32,
            op: "MsgWaitForMultipleObjectsEx (unexpected result)",
        })
}

/// Drain the queue. `true` once `WM_QUIT` was taken.
fn pump() -> bool {
    let mut msg = MSG::default();
    // SAFETY: `msg` outlives the calls; the window procedure is ours.
    unsafe {
        while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
            if msg.message == WM_QUIT {
                return true;
            }
            DispatchMessageW(&msg);
        }
    }
    false
}

fn message_loop() -> Result<()> {
    loop {
        match wait()? {
            Wake::Messages => {
                if pump() {
                    return Ok(());
                }
            }
            Wake::ShellExited => dispatch(Event::ShellExited),
            Wake::WatchdogExited => dispatch(Event::WatchdogExited),
            Wake::UiExited => {
                // The handle wins over the queue in the wait: a `DBB_QUIT_ALL` posted just before the UI left must be
                // taken first, or a clean quit would look like a crash (3.4).
                if pump() {
                    return Ok(());
                }
                dispatch(Event::UiExited);
            }
        }
    }
}

/// `dbb` run: see [`crate::run_on_current_thread`].
pub fn run(cfg: Config) -> Result<()> {
    // Below the build floor: change nothing (10, 14). Then one instance per session (7). The mutex is held to the end.
    let build = version().map(|v| v.build);
    if let Err(e) = floor_gate(build) {
        log::error!("{e}");
        return Err(e);
    }
    let _instance = match proc::acquire_instance()? {
        Acquire::Acquired(m) => m,
        Acquire::AlreadyRunning => {
            return Err(if restore_running() {
                Error::RestoreInProgress
            } else {
                Error::AlreadyRunning
            })
        }
    };
    session::install();

    let hwnd = create_window()?;
    HIDDEN_HWND.set(hwnd);
    SHARED.set_hwnd(hwnd);
    // SAFETY: plain call with a literal.
    TASKBAR_CREATED.set(unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) });
    UI_IDS.set(UiMessageIds {
        appbar_add: register_message(MSG_APPBAR_ADD),
        appbar_del: register_message(MSG_APPBAR_DEL),
        appbar_changed: register_message(MSG_APPBAR_CHANGED),
        quit_all: register_message(MSG_QUIT_ALL),
        reveal_taskbar: register_message(MSG_REVEAL_TASKBAR),
        ui_ready: register_message(MSG_UI_READY),
        tray_hosting: register_message(MSG_TRAY_HOSTING),
    });
    allow_messages(hwnd);
    CTX.with(|c| *c.borrow_mut() = Some(Ctx::new(hwnd, cfg)));

    // Nothing has changed on the desktop until `begin` has written the state file (6.1); an error here is clean.
    let begun = CTX.with(|c| match c.borrow_mut().as_mut() {
        Some(ctx) => ctx.begin(),
        None => Ok(()),
    });
    if let Err(e) = begun {
        teardown(hwnd, false);
        return Err(e);
    }
    run_deferred(); // events a sent message left while `begin` held the context
    let looped = message_loop();
    // A normal exit went through `Event::Close`. Any other end of the loop (a failed wait) still restores.
    teardown(hwnd, true);
    looped?;
    match EXIT_ERROR.with(|x| x.borrow_mut().take()) {
        Some(e) => Err(e),
        None => Ok(()),
    }
}

fn teardown(hwnd: isize, restore: bool) {
    let ctx = CTX.with(|c| c.borrow_mut().take());
    if let Some(mut ctx) = ctx {
        ctx.shutdown(restore); // no-op when `Close` did it
    }
    SHARED.set_hwnd(0); // the console handler must not post to a window that is going away
                        // SAFETY: our own window; fails harmlessly when it is already destroyed.
    let _ = unsafe { DestroyWindow(wnd::hwnd(hwnd)) };
}

/// `dbb --quit`: post `WM_CLOSE` to the running instance (7).
pub fn request_quit() -> Result<()> {
    // SAFETY: the class name is a NUL-terminated literal.
    let hwnd = unsafe { FindWindowW(CLASS_NAME, PCWSTR::null()) }.map_err(|_| Error::NotRunning)?;
    // SAFETY: plain call.
    unsafe { PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)) }.map_err(|e| Error::Os {
        code: e.code().0,
        op: "PostMessageW(WM_CLOSE)",
    })
}

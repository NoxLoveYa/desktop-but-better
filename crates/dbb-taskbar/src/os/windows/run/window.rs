//! The hidden window: its procedure, the two WinEvent callbacks, creation, the UIPI message filter.

use super::super::{session, wnd};
use super::dispatch::{dispatch, dispatch_ui};
#[cfg(debug_assertions)]
use super::FAULT;
use super::{
    kill_timer, post, post_with, CLASS_NAME, HOOK_ABSENT, HOOK_BITS, HOOK_REDISCOVER, HOOK_SHOW,
    KNOWN, LAST_HIDE, TASKBAR_CREATED, UI_IDS,
};
use crate::events::{
    decode, session_message, show_is_stale, Event, SessionMsg, WM_APP_FOREGROUND, WM_APP_SHOW,
    WM_POWERBROADCAST, WM_SETTINGCHANGE,
};
#[cfg(debug_assertions)]
use crate::events::{FAULT_TIMER_ID, WM_TIMER};
use crate::supervise::{decode_ui_message, UiMsg, SPI_SETWORKAREA};
use crate::{Error, Result};
use ::windows::core::{w, PCWSTR};
use ::windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
use ::windows::Win32::System::LibraryLoader::GetModuleHandleW;
use ::windows::Win32::UI::Accessibility::HWINEVENTHOOK;
#[cfg(debug_assertions)]
use ::windows::Win32::UI::WindowsAndMessaging::KillTimer;
use ::windows::Win32::UI::WindowsAndMessaging::{
    ChangeWindowMessageFilterEx, CreateWindowExW, DefWindowProcW, PostQuitMessage,
    RegisterClassExW, RegisterWindowMessageW, CHILDID_SELF, MSGFLT_ALLOW, OBJID_WINDOW, WM_CLOSE,
    WM_DESTROY, WNDCLASSEXW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP,
};

/// Debug aid for QA Q30: which `WM_SETTINGCHANGE` a Settings toggle sends. Compiled out of release builds with `log`.
fn log_setting_change(wparam: WPARAM, lparam: LPARAM) {
    if !log::log_enabled!(log::Level::Debug) {
        return;
    }
    let mut text = String::new();
    if lparam.0 != 0 {
        let p = lparam.0 as *const u16;
        for i in 0..64 {
            // SAFETY: for `WM_SETTINGCHANGE`, a non-zero `lParam` points to a NUL-terminated string that is valid for
            // the duration of the call; we stop at the NUL or after 64 units. Debug builds only.
            let u = unsafe { p.add(i).read_volatile() };
            if u == 0 {
                break;
            }
            text.push(char::from_u32(u32::from(u)).unwrap_or('?'));
        }
    }
    log::debug!("WM_SETTINGCHANGE wParam={:#x} lParam={:?}", wparam.0, text);
}

/// `--debug-panic` / `--debug-crash` (10), fired by the one-shot `FAULT_TIMER_ID` timer on the loop thread. The panic is
/// raised inside the window procedure, which cannot unwind: after the hook runs the process aborts, like release builds
/// (`panic = "abort"`). The crash is a write through a null pointer: no code of ours runs afterwards.
#[cfg(debug_assertions)]
fn fire_debug_fault(hwnd: HWND) {
    let _ = unsafe { KillTimer(Some(hwnd), FAULT_TIMER_ID) }; // SAFETY: our own window; one-shot
    match FAULT.get() {
        Some(crate::DebugFault::Panic) => {
            panic!("--debug-panic: deliberate panic on the loop thread")
        }
        Some(crate::DebugFault::Crash) => {
            log::error!("--debug-crash: writing through a null pointer");
            log::logger().flush();
            // SAFETY: deliberately invalid: an access violation is the point of this flag.
            unsafe { std::ptr::null_mut::<u32>().write_volatile(0xDEAD) };
        }
        None => {}
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    // 6.5: never veto, and finish the end-session work before returning (the session ends right after).
    match session_message(msg, wparam.0, lparam.0 as usize) {
        Some(SessionMsg::Query) => return LRESULT(1),
        Some(SessionMsg::Ending { close_app }) => {
            session::end_session(close_app);
            return LRESULT(0);
        }
        Some(SessionMsg::Cancelled) => return LRESULT(0),
        None => {}
    }
    #[cfg(debug_assertions)]
    if msg == WM_TIMER && wparam.0 == FAULT_TIMER_ID {
        fire_debug_fault(hwnd);
        return LRESULT(0);
    }
    if let Some(m) = decode_ui_message(UI_IDS.get(), msg, wparam.0, lparam.0) {
        dispatch_ui(m);
        return LRESULT(0);
    }
    let ev = if msg == WM_APP_SHOW {
        let bits = HOOK_BITS.replace(0);

        Some(if bits & HOOK_REDISCOVER != 0 {
            Event::Rediscover
        } else {
            Event::Show
        })
    } else {
        decode(msg, wparam.0, TASKBAR_CREATED.get())
    };
    match ev {
        Some(ev) => {
            if msg == WM_SETTINGCHANGE {
                log_setting_change(wparam, lparam);
                if wparam.0 == SPI_SETWORKAREA {
                    // Queued ahead of the event below, so the grace window is open when its sweep runs.
                    dispatch_ui(UiMsg::WorkAreaChanged);
                }
            }
            if ev == Event::Timer {
                // `SetTimer` repeats: this one is one-shot. The reactor re-arms if deadlines remain.
                kill_timer(wnd::raw(hwnd));
            }
            dispatch(ev);
            LRESULT(isize::from(msg == WM_POWERBROADCAST)) // TRUE grants the broadcast; everything else is 0
        }
        None if msg == WM_DESTROY => {
            // SAFETY: plain call on the loop thread.
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        // SAFETY: the arguments are the ones we were called with.
        None => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

/// The WinEvent callback (5.4 A): cheapest test first, no allocation, no blocking call, no panic, no log. It never
/// touches the context; it records what it saw and posts one coalesced `WM_APP_SHOW`.
pub(super) unsafe extern "system" fn win_event_proc(
    _hook: HWINEVENTHOOK,
    _event: u32,
    hwnd: HWND,
    id_object: i32,
    id_child: i32,
    _thread: u32,
    event_time: u32,
) {
    if id_object != OBJID_WINDOW.0 || id_child != CHILDID_SELF as i32 {
        return;
    }
    let h = wnd::raw(hwnd);
    if h == 0 {
        return;
    }
    let bit = if KNOWN.get().contains(&h) {
        // Explorer showed it before our queued hide ran (a slow `ABM_SETSTATE` delays it): that hide undoes this show.
        if show_is_stale(event_time, LAST_HIDE.get()) {
            return;
        }
        HOOK_SHOW
    } else if wnd::is_taskbar_candidate(h, HOOK_ABSENT.get()) {
        HOOK_REDISCOVER
    } else {
        return;
    };
    let before = HOOK_BITS.get();
    HOOK_BITS.set(before | bit);
    if before == 0 && !post(WM_APP_SHOW) {
        HOOK_BITS.set(0); // not posted: let the next event try again
    }
}

/// The foreground hook's callback (3.6), installed only during a reveal: it posts the new foreground window to the
/// hidden window and touches nothing else, like the callback above (the context may be busy in a call into explorer).
pub(super) unsafe extern "system" fn foreground_event_proc(
    _hook: HWINEVENTHOOK,
    _event: u32,
    hwnd: HWND,
    _id_object: i32,
    _id_child: i32,
    _thread: u32,
    _event_time: u32,
) {
    let h = wnd::raw(hwnd);
    if h != 0 {
        post_with(WM_APP_FOREGROUND, h as usize);
    }
}

pub(super) fn create_window() -> Result<isize> {
    // SAFETY: plain calls. The class and window are used only on this thread.
    unsafe {
        let module = GetModuleHandleW(None).map_err(|e| Error::Os {
            code: e.code().0,
            op: "GetModuleHandleW",
        })?;
        let instance = HINSTANCE(module.0);
        let class = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wndproc),
            hInstance: instance,
            lpszClassName: CLASS_NAME,
            ..Default::default()
        };
        // 0 also when the class exists already; `CreateWindowExW` then still works, or reports the real error.
        let _ = RegisterClassExW(&class);
        // A top-level popup that is never shown: it must be top-level to receive the `TaskbarCreated` broadcast
        // (message-only windows do not, 3.4).
        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            CLASS_NAME,
            w!(""),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(instance),
            None,
        )
        .map_err(|e| Error::Os {
            code: e.code().0,
            op: "CreateWindowExW",
        })?;
        Ok(wnd::raw(hwnd))
    }
}

/// 3.4: allow the registered `TaskbarCreated` through UIPI, harmless when not elevated. `WM_SETTINGCHANGE` too: it
/// comes from explorer (medium integrity) and is our auto-hide trigger. `WM_CLOSE` too, so `dbb --quit` from a normal
/// console reaches an instance someone started elevated (7). The `DBB_*` messages too, so an elevated guard still hears
/// its UI (3.3); `DBB_APPBAR_ADD` is checked against the UI's process id, so this adds no trust.
pub(super) fn allow_messages(hwnd: isize) {
    let tc = TASKBAR_CREATED.get();
    let ids = UI_IDS.get();
    for msg in [
        tc,
        WM_SETTINGCHANGE,
        WM_CLOSE,
        ids.appbar_add,
        ids.appbar_del,
        ids.appbar_changed,
        ids.quit_all,
        ids.reveal_taskbar,
        ids.ui_ready,
        ids.tray_hosting,
    ] {
        if msg == 0 {
            continue;
        }
        // SAFETY: our own window; no struct is requested back.
        if let Err(e) =
            unsafe { ChangeWindowMessageFilterEx(wnd::hwnd(hwnd), msg, MSGFLT_ALLOW, None) }
        {
            log::warn!("ChangeWindowMessageFilterEx({msg:#x}) failed: {e}");
        }
    }
}

/// `RegisterWindowMessageW` for one of the `DBB_*` names; 0 when it fails (the message then never matches).
pub(super) fn register_message(name: &str) -> u32 {
    let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
    // SAFETY: `wide` is NUL-terminated and outlives the call.
    let id = unsafe { RegisterWindowMessageW(PCWSTR(wide.as_ptr())) };
    if id == 0 {
        log::warn!("RegisterWindowMessageW({name}) failed: the UI cannot use this message");
    }
    id
}

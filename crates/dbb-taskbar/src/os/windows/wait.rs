//! `dbb --restore` and the watchdog, 6.6 step 2: wait for explorer's taskbar with the global show hook plus
//! `TaskbarCreated`, bounded by a timeout. A hidden top-level window (the broadcast needs one) and a
//! `MsgWaitForMultipleObjectsEx` wait with a timeout: the thread sleeps in the kernel, nothing polls. Build step 7.

use super::{now_ms, wnd};
use ::windows::core::{w, PCWSTR};
use ::windows::Win32::Foundation::{
    HINSTANCE, HWND, LPARAM, LRESULT, WAIT_FAILED, WAIT_TIMEOUT, WPARAM,
};
use ::windows::Win32::System::LibraryLoader::GetModuleHandleW;
use ::windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use ::windows::Win32::UI::WindowsAndMessaging::{
    ChangeWindowMessageFilterEx, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW,
    MsgWaitForMultipleObjectsEx, PeekMessageW, RegisterClassExW, RegisterWindowMessageW,
    CHILDID_SELF, EVENT_OBJECT_SHOW, MSG, MSGFLT_ALLOW, MWMO_INPUTAVAILABLE, OBJID_WINDOW,
    PM_REMOVE, QS_ALLINPUT, WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS, WNDCLASSEXW,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP,
};
use std::cell::Cell;

/// Not the guard's class: `dbb --quit` must never find a waiting `--restore`.
const CLASS_NAME: PCWSTR = w!("DesktopButBetter.DbbWait");

thread_local! {
    /// A taskbar (or `TaskbarCreated`) was seen since the last wait.
    static SEEN: Cell<bool> = const { Cell::new(false) };
    static TASKBAR_CREATED: Cell<u32> = const { Cell::new(0) };
}

struct Parts {
    hwnd: isize,
    hook: HWINEVENTHOOK,
}

/// Creates its window and hook on the first [`Waiter::wait`] and removes them when dropped. Not `Send`: the thread that
/// waits owns it.
#[derive(Default)]
pub struct Waiter {
    parts: Option<Parts>,
    failed: bool,
}

impl Waiter {
    /// Blocks until a taskbar may have appeared (`true`) or `ms` passed (`false`). The caller re-reads the taskbar list.
    /// `false` also when the window or the hook could not be created: then there is no way to wait for an event.
    pub fn wait(&mut self, ms: u64) -> bool {
        if self.parts.is_none() && !self.failed {
            match Parts::create() {
                Ok(p) => self.parts = Some(p),
                Err(e) => {
                    log::error!("restore: cannot wait for explorer: {e}");
                    self.failed = true;
                }
            }
        }
        if self.parts.is_none() {
            return false;
        }
        let deadline = now_ms().saturating_add(ms);
        loop {
            if SEEN.replace(false) {
                return true;
            }
            let left = deadline.saturating_sub(now_ms());
            if left == 0 {
                return false;
            }
            // SAFETY: no handles; the queue is this thread's. A finite timeout below INFINITE.
            let r = unsafe {
                MsgWaitForMultipleObjectsEx(
                    None,
                    left.min(0x7FFF_FFFF) as u32,
                    QS_ALLINPUT,
                    MWMO_INPUTAVAILABLE,
                )
            };
            if r == WAIT_TIMEOUT {
                return SEEN.replace(false);
            }
            if r == WAIT_FAILED {
                log::error!("restore: wait failed");
                return false;
            }
            pump();
        }
    }
}

impl Drop for Waiter {
    fn drop(&mut self) {
        if let Some(p) = self.parts.take() {
            // SAFETY: both were created on this thread by `Parts::create` and are not used again.
            unsafe {
                let _ = UnhookWinEvent(p.hook);
                let _ = DestroyWindow(wnd::hwnd(p.hwnd));
            }
        }
    }
}

impl Parts {
    fn create() -> Result<Self, String> {
        // SAFETY: plain calls; the class, window and hook are used on this thread only.
        unsafe {
            TASKBAR_CREATED.set(RegisterWindowMessageW(w!("TaskbarCreated")));
            let module = GetModuleHandleW(None).map_err(|e| format!("GetModuleHandleW: {e}"))?;
            let instance = HINSTANCE(module.0);
            let class = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(wndproc),
                hInstance: instance,
                lpszClassName: CLASS_NAME,
                ..Default::default()
            };
            let _ = RegisterClassExW(&class);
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
            .map_err(|e| format!("CreateWindowExW: {e}"))?;
            let tc = TASKBAR_CREATED.get();
            if tc != 0 {
                // Harmless when not elevated (3.4).
                let _ = ChangeWindowMessageFilterEx(hwnd, tc, MSGFLT_ALLOW, None);
            }
            let hook = SetWinEventHook(
                EVENT_OBJECT_SHOW,
                EVENT_OBJECT_SHOW,
                None,
                Some(win_event_proc),
                0,
                0,
                WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
            );
            if hook.is_invalid() {
                let _ = DestroyWindow(hwnd);
                return Err("SetWinEventHook failed".to_owned());
            }
            Ok(Self {
                hwnd: wnd::raw(hwnd),
                hook,
            })
        }
    }
}

fn pump() {
    let mut msg = MSG::default();
    // SAFETY: `msg` outlives the calls; the window procedure is ours.
    unsafe {
        while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
            DispatchMessageW(&msg);
        }
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let tc = TASKBAR_CREATED.get();
    if tc != 0 && msg == tc {
        SEEN.set(true);
    }
    // SAFETY: the arguments are the ones we were called with.
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

/// A taskbar-class window of explorer was shown. Cheap, allocation-free, never panics (the same test as the guard's hook).
unsafe extern "system" fn win_event_proc(
    _hook: HWINEVENTHOOK,
    _event: u32,
    hwnd: HWND,
    id_object: i32,
    id_child: i32,
    _thread: u32,
    _time: u32,
) {
    if id_object != OBJID_WINDOW.0 || id_child != CHILDID_SELF as i32 {
        return;
    }
    let h = wnd::raw(hwnd);
    if h != 0 && wnd::is_taskbar_candidate(h, true) {
        SEEN.set(true);
    }
}

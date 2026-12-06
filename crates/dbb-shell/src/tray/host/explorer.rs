//! Explorer's own tray window, the z-order of ours and the `TaskbarCreated` broadcast.

use std::sync::atomic::Ordering;

use windows::core::{w, BOOL, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::Accessibility::HWINEVENTHOOK;
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, FindWindowW, GetDesktopWindow, PostMessageW, RegisterWindowMessageW, SetTimer,
    SetWindowPos, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
};

use super::steps::{broadcast_target, needs_raise, RebroadcastGate};
use super::{
    bump, guarded, hwnd_of, pid_of, raw, wide, with_state, CLASS, HOST_HWND, RAISE_ARMED,
    RAISE_DEBOUNCE_MS, REBROADCAST_AFTER_RESTART_MS, TIMER_RAISE, TIMER_RESTART,
};
// --- explorer, z-order ----------------------------------------------------------------------------------------------

/// Explorer's own `Shell_TrayWnd` (`dbb_taskbar`'s lookup: the one owned by the process of the shell window; while there is
/// no shell window, explorer restarting, the first whose process image is explorer's), never `skip` (ours).
pub fn find_explorer_tray(skip: isize) -> Option<(isize, u32)> {
    explorer_tray_not(dbb_taskbar::os::windows::explorer_primary_taskbar(), skip)
        .map(|h| (h, pid_of(h)))
}

/// `found` unless it is `skip`: our own window must never be taken for explorer's (it would forward every call to itself).
pub(super) fn explorer_tray_not(found: Option<isize>, skip: isize) -> Option<isize> {
    found.filter(|h| *h != skip)
}

/// What `FindWindow("Shell_TrayWnd")` returns now: the window an app that looks the taskbar up reaches first.
fn first_tray() -> isize {
    let class = wide(CLASS);
    // SAFETY: `class` is NUL-terminated and outlives the call.
    unsafe { FindWindowW(PCWSTR(class.as_ptr()), PCWSTR::null()) }
        .map(raw)
        .unwrap_or(0)
}

pub(super) fn raise_to_top(ours: isize) -> bool {
    bump(|c| &c.raises);
    // SAFETY: our own window; no activation, no move, no resize.
    unsafe {
        SetWindowPos(
            hwnd_of(ours),
            Some(HWND_TOPMOST),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        )
    }
    .is_ok()
}

/// The z-order check: raises the window when an app would find another `Shell_TrayWnd` first. Rate-limited.
pub(super) fn raise_if_needed() {
    let first = first_tray();
    let Some((ours, allowed)) = with_state(|s| {
        let now = s.start.elapsed().as_millis() as u64;
        (s.ours, s.limiter.allow(now))
    }) else {
        return;
    };
    if !needs_raise(first, ours) {
        return;
    }
    if !allowed {
        log::warn!("tray host: explorer's taskbar keeps getting above ours; not raising again for a moment");
        return;
    }
    log::debug!("tray host: {first:#x} was found before our window {ours:#x}: raising it");
    raise_to_top(ours);
}

pub(super) const EVENT_OBJECT_REORDER: u32 = 0x8004;
pub(super) const WINEVENT_OUTOFCONTEXT: u32 = 0x0000;
pub(super) const WINEVENT_SKIPOWNPROCESS: u32 = 0x0002;

/// The desktop announced a z-order change of its windows: one timer checks the order shortly after the first of a burst.
/// Every call is a wake-up of the thread: it is counted (`Counters::reorder_events`, `DBB_TRACE`'s `tray-reorder`).
pub(super) unsafe extern "system" fn on_reorder(
    _hook: HWINEVENTHOOK,
    _event: u32,
    hwnd: HWND,
    _object: i32,
    _child: i32,
    _thread: u32,
    _time: u32,
) {
    guarded("the z-order hook", (), || reorder_event(hwnd));
}

fn reorder_event(hwnd: HWND) {
    bump(|c| &c.reorder_events);
    crate::trace::count("tray-reorder", 0);
    // SAFETY: a plain call.
    if hwnd != unsafe { GetDesktopWindow() } {
        return;
    }
    bump(|c| &c.reorder_desktop);
    let ours = HOST_HWND.load(Ordering::Acquire);
    if ours != 0 && !RAISE_ARMED.swap(true, Ordering::AcqRel) {
        // SAFETY: a one-shot timer on our own window (this thread), killed when it fires.
        unsafe { SetTimer(Some(hwnd_of(ours)), TIMER_RAISE, RAISE_DEBOUNCE_MS, None) };
    }
}

// --- the broadcast --------------------------------------------------------------------------------------------------

pub(super) fn taskbar_created() -> u32 {
    // SAFETY: the name is a NUL-terminated literal.
    unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) }
}

/// Posts `TaskbarCreated` to every top-level window except those of the processes in `skip`: apps add their icons again to
/// whoever answers first. `true` when the message is registered and the enumeration ran.
pub fn broadcast_taskbar_created(skip: &[u32]) -> bool {
    let msg = taskbar_created();
    if msg == 0 {
        return false;
    }
    struct Args<'a> {
        msg: u32,
        skip: &'a [u32],
    }
    unsafe extern "system" fn each(h: HWND, lp: LPARAM) -> BOOL {
        // SAFETY: `lp` is the address of the `Args` the caller keeps alive during the synchronous enumeration.
        let args = unsafe { &*(lp.0 as *const Args<'_>) };
        if broadcast_target(pid_of(raw(h)), args.skip) {
            // SAFETY: a post of a registered message to a top-level window; a window that went away fails harmlessly.
            let _ = unsafe { PostMessageW(Some(h), args.msg, WPARAM(0), LPARAM(0)) };
        }
        BOOL(1)
    }
    let args = Args { msg, skip };
    // SAFETY: `args` outlives the call, which is synchronous; the callback only reads it.
    unsafe { EnumWindows(Some(each), LPARAM(&args as *const Args<'_> as isize)) }.is_ok()
}

/// Explorer restarted (`TaskbarCreated` reached our window): its new taskbar may be above ours, so ours goes up at once;
/// explorer's window is looked up again; and one timer later the window is raised again and the other programs are told
/// once more (apps first re-added their icons to explorer's new taskbar).
pub(super) fn on_taskbar_created(h: HWND) -> LRESULT {
    bump(|c| &c.restarts);
    let (real, allowed) = with_state(|s| {
        s.explorer = 0;
        (
            s.real,
            s.limiter.allow(s.start.elapsed().as_millis() as u64),
        )
    })
    .unwrap_or((false, false));
    if real {
        log::info!("tray host: explorer restarted (TaskbarCreated): raising the window, telling the apps again in {REBROADCAST_AFTER_RESTART_MS} ms");
        // Through the same limiter as every raise: a program that sends `TaskbarCreated` in a loop cannot make us raise in one.
        if allowed {
            raise_to_top(raw(h));
        } else {
            log::warn!("tray host: too many raises just now; the window is not raised for this TaskbarCreated");
        }
        // SAFETY: a one-shot timer on our own window; a second `TaskbarCreated` in the meantime moves it.
        unsafe { SetTimer(Some(h), TIMER_RESTART, REBROADCAST_AFTER_RESTART_MS, None) };
    }
    LRESULT(0)
}

/// The timer after a restart: raise again, tell the apps again (at most once per [`RebroadcastGate::MIN_GAP_MS`]).
pub(super) fn on_restart_timer() {
    let Some((ours, raise, allowed, skip)) = with_state(|s| {
        let now = s.start.elapsed().as_millis() as u64;
        (
            s.ours,
            s.limiter.allow(now),
            s.gate.allow(now),
            s.skip.clone(),
        )
    }) else {
        return;
    };
    if raise {
        raise_to_top(ours);
    }
    if allowed {
        let ok = broadcast_taskbar_created(&skip);
        log::info!(
            "tray host: TaskbarCreated broadcast after the restart {}",
            if ok { "posted" } else { "failed" }
        );
    } else {
        log::warn!(
            "tray host: TaskbarCreated came again within {} ms; not telling the apps again",
            RebroadcastGate::MIN_GAP_MS
        );
    }
}

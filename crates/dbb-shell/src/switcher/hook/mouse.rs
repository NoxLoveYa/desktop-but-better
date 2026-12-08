//! The scoped mouse hook (`docs/start-launcher.md` 2.3): a `WH_MOUSE_LL` hook that exists only while a Win key is held,
//! so a click or a wheel turn marks the hold as not clean. None at rest. The Win machine says when ([`MouseHook`]): the
//! keyboard procedure posts `ARM_MOUSE` and `DISARM_MOUSE` thread messages and the loop installs and removes the hook
//! (installing is never done inside the procedure). The mouse procedure passes every event.

use std::cell::Cell;
use std::panic::{catch_unwind, AssertUnwindSafe};

use dbb_launcher::winkey::{Mouse, MouseHook};
use windows::Win32::Foundation::{HINSTANCE, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, SetWindowsHookExW, UnhookWindowsHookEx, HHOOK, MSLLHOOKSTRUCT, WH_MOUSE_LL,
};

use super::hooks::HOOKS;
use super::keyio::win_held;
use super::launch::{post_self, with_state};
use super::{HC_ACTION, MSG_DISARM_MOUSE};
use crate::switcher::rules::mouse_event;

thread_local! {
    static HOOK: Cell<Option<HHOOK>> = const { Cell::new(None) };
}

/// `ARM_MOUSE`: install the hook (once; a second `Arm` changes nothing), but only while the keyboard hook is held and the
/// machine is still in a hold that asked for it: the message may reach the loop after the hold ended (or the hook went),
/// and a mouse hook nobody needs is one more hook in the system's chain.
pub(super) fn arm() {
    if HOOK.get().is_some() || !wanted() {
        return;
    }
    // SAFETY: a plain call; null asks for this process's module.
    let module = unsafe { GetModuleHandleW(None) }.map(HINSTANCE::from).ok();
    // SAFETY: `mouse_proc` is a plain function that never unwinds into Windows.
    match unsafe { SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_proc), module, 0) } {
        Ok(h) => HOOK.set(Some(h)),
        Err(e) => log::warn!(
            "launcher: SetWindowsHookExW(WH_MOUSE_LL) failed: {e}; Win+click still opens the panel"
        ),
    }
}

fn wanted() -> bool {
    let keyboard = HOOKS
        .try_with(|h| h.try_borrow().is_ok_and(|h| h.keyboard_held()))
        .unwrap_or(false);
    keyboard && with_state(|s| s.mouse_wanted()).unwrap_or(false)
}

/// `DISARM_MOUSE`, and every end of the keyboard hook: remove the hook (nothing when it is not there).
pub(super) fn remove() {
    if let Some(h) = HOOK.try_with(Cell::take).ok().flatten() {
        // SAFETY: the handle came from `SetWindowsHookExW` on this thread. Failing (Windows took it) is harmless.
        let _ = unsafe { UnhookWindowsHookEx(h) };
    }
}

unsafe extern "system" fn mouse_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION {
        // A panic must not unwind into Windows; the event passes either way.
        let _ = catch_unwind(AssertUnwindSafe(|| on_mouse(wparam.0 as u32, lparam)));
    }
    // SAFETY: forwarding the call this procedure got.
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

/// One mouse event. A button down or a wheel turn is the machine's `Mouse` event; any other event (a move, a release)
/// only ends a hold whose Win key is up (its up never came here), because a hook that is not armed any more must not
/// stay: the machine answers `Disarm` for it.
fn on_mouse(message: u32, lparam: LPARAM) {
    // SAFETY: for `HC_ACTION` Windows passes a pointer to an `MSLLHOOKSTRUCT` valid for this call.
    let time = unsafe { &*(lparam.0 as *const MSLLHOOKSTRUCT) }.time;
    let win = win_held();
    let answer = with_state(|s| match mouse_event(message) {
        Some(m) => s.mouse(m, time, win),
        None if !win => s.mouse(Mouse::Button, time, false),
        None => MouseHook::Keep,
    });
    if answer == Some(MouseHook::Disarm) {
        post_self(MSG_DISARM_MOUSE, 0);
    }
}

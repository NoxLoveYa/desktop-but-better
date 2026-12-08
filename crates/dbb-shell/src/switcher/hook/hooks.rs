//! What the hook thread holds: the keyboard hook and the two WinEvent hooks that tell when Windows' own switcher (or
//! Start, while the launcher is active) took the foreground, which means our hook may have been removed silently.

use std::cell::RefCell;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, Ordering};

use windows::Win32::Foundation::{HINSTANCE, HWND};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::WindowsAndMessaging::{
    GetClassNameW, GetForegroundWindow, SetWindowsHookExW, UnhookWindowsHookEx, HHOOK,
    WH_KEYBOARD_LL,
};

use super::proc::ll_proc;
use super::ui::{launcher_active, COUNTERS};
use super::{launch, WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS};
use crate::switcher::rules::{
    plan, start_reinstalls, winevent_reinstalls, Step, EVENT_SYSTEM_FOREGROUND,
    EVENT_SYSTEM_SWITCHSTART,
};

thread_local! {
    pub(super) static HOOKS: RefCell<Hooks> = const { RefCell::new(Hooks::new()) };
}

/// What this thread holds: the keyboard hook and the two WinEvent hooks.
pub(super) struct Hooks {
    pub(super) enabled: bool,
    keyboard: Option<HHOOK>,
    events: [Option<HWINEVENTHOOK>; 2],
}

impl Hooks {
    const fn new() -> Self {
        Self {
            enabled: false,
            keyboard: None,
            events: [None, None],
        }
    }

    /// The keyboard hook is installed now.
    pub(super) fn keyboard_held(&self) -> bool {
        self.keyboard.is_some()
    }

    pub(super) fn apply(&mut self, want: bool, force: bool) {
        if !self.enabled {
            return;
        }
        match plan(want, self.keyboard.is_some(), force) {
            Step::Nothing => {}
            Step::Install => {
                self.install_keyboard();
                // The events only matter while the hook is held.
                if self.keyboard.is_some() {
                    self.install_events();
                }
            }
            Step::Uninstall => self.remove_all(),
            Step::Reinstall => {
                self.remove_keyboard();
                self.install_keyboard();
                COUNTERS.reinstalls.fetch_add(1, Ordering::Relaxed);
                crate::trace::count("switch-reinstall", 0);
                log::debug!("keyboard hook: installed again");
            }
        }
    }

    fn install_keyboard(&mut self) {
        // SAFETY: a plain call; null asks for this process's module.
        let module = unsafe { GetModuleHandleW(None) }.map(HINSTANCE::from).ok();
        // SAFETY: `ll_proc` is a plain function that never unwinds into Windows.
        match unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(ll_proc), module, 0) } {
            Ok(h) => {
                // No session can be open on a hook that was just made.
                super::reset_switcher_machine();
                self.keyboard = Some(h);
                log::debug!("keyboard hook: installed");
            }
            Err(e) => {
                log::warn!(
                    "keyboard hook: SetWindowsHookExW failed: {e}; Windows' Alt+Tab and Start stay"
                )
            }
        }
    }

    fn remove_keyboard(&mut self) {
        if let Some(h) = self.keyboard.take() {
            // SAFETY: the handle came from `SetWindowsHookExW` on this thread. Failing (Windows took it) is harmless.
            let _ = unsafe { UnhookWindowsHookEx(h) };
            // Keys the Win machine held reach the app, its timer and mouse hook go, and its state starts over.
            launch::give_back();
        }
    }

    fn install_events(&mut self) {
        for (slot, event) in self
            .events
            .iter_mut()
            .zip([EVENT_SYSTEM_SWITCHSTART, EVENT_SYSTEM_FOREGROUND])
        {
            if slot.is_some() {
                continue;
            }
            // SAFETY: out of context: the callback runs on this thread between two messages. Our own windows skipped.
            let h = unsafe {
                SetWinEventHook(
                    event,
                    event,
                    None,
                    Some(on_winevent),
                    0,
                    0,
                    WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
                )
            };
            if h.is_invalid() {
                log::warn!("keyboard hook: no WinEvent hook for event {event:#x}");
            } else {
                *slot = Some(h);
            }
        }
    }

    pub(super) fn remove_all(&mut self) {
        self.remove_keyboard();
        for slot in &mut self.events {
            if let Some(h) = slot.take() {
                // SAFETY: the handle came from `SetWinEventHook` on this thread.
                let _ = unsafe { UnhookWinEvent(h) };
            }
        }
    }
}

impl Drop for Hooks {
    fn drop(&mut self) {
        self.remove_all();
    }
}

// --- Windows' own switcher or Start appeared ---------------------------------------------------------------------------

/// Set once the class of the foreground at a Windows Alt+Tab was logged (desktop check 10 of the spec).
static CLASS_LOGGED: AtomicBool = AtomicBool::new(false);

unsafe extern "system" fn on_winevent(
    _hook: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    _object: i32,
    _child: i32,
    _thread: u32,
    _time: u32,
) {
    let _ = catch_unwind(AssertUnwindSafe(|| winevent(event, hwnd)));
}

fn winevent(event: u32, hwnd: HWND) {
    crate::trace::count("switch-winevent", event);
    let class = (event == EVENT_SYSTEM_FOREGROUND).then(|| class_of(hwnd));
    if event == EVENT_SYSTEM_SWITCHSTART && !CLASS_LOGGED.swap(true, Ordering::Relaxed) {
        // SAFETY: a plain call.
        let front = class_of(unsafe { GetForegroundWindow() });
        log::info!(
            "switcher hook: Windows' own switcher started; the foreground class is {front:?}"
        );
    }
    // Windows' Start in front while the launcher is active: our hook may be gone (asked only for a foreground event).
    let start =
        event == EVENT_SYSTEM_FOREGROUND && launcher_active() && crate::top_bar::start_is_front();
    if winevent_reinstalls(event, class.as_deref())
        || start_reinstalls(event, launcher_active(), start)
    {
        // The hook is not in use here (this is a message of the loop), so the borrow is free.
        HOOKS.with(|h| {
            if let Ok(mut h) = h.try_borrow_mut() {
                h.apply(true, true);
            }
        });
    }
}

fn class_of(hwnd: HWND) -> String {
    let mut buf = [0u16; 128];
    // SAFETY: `buf` outlives the call; an invalid window gives 0.
    let n = unsafe { GetClassNameW(hwnd, &mut buf) };
    String::from_utf16_lossy(&buf[..usize::try_from(n).unwrap_or(0)])
}

//! What the hook procedure reads from and sends to the keyboard: the modifier states and the mask key. Plain calls, no
//! allocation, no lock (the procedure runs under the system's timeout, `docs/window-switching.md` 3.3).

use std::sync::atomic::Ordering;

use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS,
    KEYEVENTF_KEYUP, VIRTUAL_KEY,
};

use super::ui::COUNTERS;
use crate::switcher::keys::MASK_VK;
use crate::switcher::rules::MASK_TAG;

/// The mask key, down and up (`docs/window-switching.md` 3.3): the app in front saw Alt go down and gets no Tab, so
/// Windows would open its menu when Alt goes up. A key typed in between, even one nothing is bound to, ends that. Sent
/// from the procedure itself, not after it: Alt's release may be the next event the system takes. The UI also sends it
/// over a fullscreen app so Windows lets the foreground through. `true`: both events were taken.
pub fn send_mask_key() -> bool {
    let key = |flags: KEYBD_EVENT_FLAGS| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(MASK_VK),
                wScan: 0,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: MASK_TAG,
            },
        },
    };
    let inputs = [key(KEYBD_EVENT_FLAGS(0)), key(KEYEVENTF_KEYUP)];
    // SAFETY: `inputs` is a live array and the size is that of one `INPUT`.
    let sent = unsafe { SendInput(&inputs, size_of::<INPUT>() as i32) };
    COUNTERS.masks.fetch_add(1, Ordering::Relaxed);
    if sent != 2 {
        COUNTERS.mask_failures.fetch_add(1, Ordering::Relaxed);
    }
    sent == 2
}

/// `(shift, ctrl, win)` held now.
pub(super) fn read_modifiers() -> (bool, bool, bool) {
    const VK_SHIFT: i32 = 0x10;
    const VK_CONTROL: i32 = 0x11;
    const VK_LWIN: i32 = 0x5B;
    const VK_RWIN: i32 = 0x5C;
    let held = |vk: i32| {
        // SAFETY: a plain call.
        (unsafe { GetAsyncKeyState(vk) } as u16) & 0x8000 != 0
    };
    (
        held(VK_SHIFT),
        held(VK_CONTROL),
        held(VK_LWIN) || held(VK_RWIN),
    )
}

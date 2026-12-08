//! What the hook procedure reads from and sends to the keyboard: the modifier states and the mask key. Plain calls, no
//! allocation, no lock (the procedure runs under the system's timeout, `docs/window-switching.md` 3.3).

use std::sync::atomic::Ordering;

use windows::Win32::UI::Accessibility::{SKF_STICKYKEYSON, STICKYKEYS};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS,
    KEYEVENTF_KEYUP, VIRTUAL_KEY,
};
use windows::Win32::UI::WindowsAndMessaging::{
    SystemParametersInfoW, SPI_GETSTICKYKEYS, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
};

use super::ui::COUNTERS;
use crate::switcher::keys::MASK_VK;
use crate::switcher::rules::{Physical, MASK_TAG};

/// The mask key, down and up (`docs/window-switching.md` 3.3): the app in front saw Alt go down and gets no Tab, so
/// Windows would open its menu when Alt goes up. A key typed in between, even one nothing is bound to, ends that. Sent
/// from the procedure itself, not after it: Alt's release may be the next event the system takes. `true`: both events
/// were taken.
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

/// The physical key states the Win machine needs for a key down of `vk`, read before the event is processed.
pub(super) fn read_physical(vk: u32) -> Physical {
    const VK_SHIFT: i32 = 0x10;
    const VK_CONTROL: i32 = 0x11;
    let held = |vk: i32| {
        // SAFETY: a plain call.
        (unsafe { GetAsyncKeyState(vk) } as u16) & 0x8000 != 0
    };
    Physical {
        repeat: held(vk as i32),
        wins_down: u8::from(held(VK_LWIN)) | u8::from(held(VK_RWIN)) << 1,
        ctrl: held(VK_CONTROL),
        shift: held(VK_SHIFT),
    }
}

/// Either Windows key is physically down now.
pub(super) fn win_held() -> bool {
    // SAFETY: plain calls.
    [VK_LWIN, VK_RWIN]
        .into_iter()
        .any(|vk| (unsafe { GetAsyncKeyState(vk) } as u16) & 0x8000 != 0)
}

/// Sends `inputs` as one batch and returns how many events the system took.
pub(super) fn send_inputs(inputs: &[INPUT]) -> u32 {
    // SAFETY: `inputs` is a live slice and the size is that of one `INPUT`.
    unsafe { SendInput(inputs, size_of::<INPUT>() as i32) }
}

/// Whether Sticky Keys is on (`SPI_GETSTICKYKEYS`, `SKF_STICKYKEYSON`). Read where the launcher's gate is recomputed,
/// never per key; a failed read counts as off.
pub fn sticky_keys_on() -> bool {
    let mut sk = STICKYKEYS {
        cbSize: size_of::<STICKYKEYS>() as u32,
        ..Default::default()
    };
    // SAFETY: `sk` is a live local with its size set; the call writes only inside it.
    let read = unsafe {
        SystemParametersInfoW(
            SPI_GETSTICKYKEYS,
            sk.cbSize,
            Some(std::ptr::from_mut(&mut sk).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    read.is_ok() && sk.dwFlags.0 & SKF_STICKYKEYSON.0 != 0
}

const VK_LWIN: i32 = 0x5B;
const VK_RWIN: i32 = 0x5C;

/// `(shift, ctrl, win)` held now.
pub(super) fn read_modifiers() -> (bool, bool, bool) {
    const VK_SHIFT: i32 = 0x10;
    const VK_CONTROL: i32 = 0x11;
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

//! The microphone item's message and its hotkey (`docs/audio-items.md` 5.5, 7.3).
//!
//! * [`WM_APP_MIC`]: `dbb_win::audio::mic`'s worker changed what the UI shows (the mute, the apps that capture, the devices,
//!   and the level while the popover is open). The handler is `App::on_mic`.
//! * [`MIC_HOTKEY_ID`]: the `wParam` of the `WM_HOTKEY` the mute shortcut sends to the app window.

use std::sync::atomic::{AtomicBool, Ordering};

use windows::Win32::UI::WindowsAndMessaging::WM_APP;

use super::post_once;

/// The microphone worker has news (`post_mic`). Clear of the other ids of this file (1 to 0x19); listed in `APP_MESSAGES`.
pub const WM_APP_MIC: u32 = WM_APP + 0x1A;
/// `RegisterHotKey`'s id of the mute shortcut. The dock's Esc during a drag is `dock::wm::HOTKEY_ESC` (0x40).
pub const MIC_HOTKEY_ID: i32 = 0x4D;

static MIC_PENDING: AtomicBool = AtomicBool::new(false);

/// Posts [`WM_APP_MIC`] unless one is already queued. Callable from any thread (the microphone worker's).
pub fn post_mic() {
    post_once(&MIC_PENDING, WM_APP_MIC);
}

/// The handler calls this first, so a change during the handler queues the next message.
pub fn take_mic() {
    MIC_PENDING.store(false, Ordering::Release);
}

#[cfg(test)]
mod tests;

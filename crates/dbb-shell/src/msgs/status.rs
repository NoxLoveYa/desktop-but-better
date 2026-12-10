//! The messages of the keyboard layout, Bluetooth and system stats items (`docs/status-items-extra.md` 3.3). Each is posted
//! by its worker (or by a shell hook) with one message in flight at a time: the handler takes the flag first, so a change
//! during the handler queues the next one. A post that was queued is counted under `DBB_TRACE` (`keyboard-posts`,
//! `bluetooth-posts`; the stats' own counter is `stats-ticks`, one per sample).

use std::sync::atomic::{AtomicBool, Ordering};

use windows::Win32::UI::WindowsAndMessaging::WM_APP;

use super::post;

/// The input language or the list of input methods changed (`dbb_win::keyboard`'s worker, or the shell hook's
/// `HSHELL_LANGUAGE`): the keyboard item and an open keyboard popover read the state again. Clear of the other ids of
/// this block (1 to 0x19); listed in `APP_MESSAGES`.
pub const WM_APP_KEYBOARD: u32 = WM_APP + 0x1A;
/// The radio or a paired device changed (`dbb_win::bluetooth`'s worker): the Bluetooth item and an open popover read the
/// state again.
pub const WM_APP_BLUETOOTH: u32 = WM_APP + 0x1B;
/// The shown text of the stats item changed or the popover is open (`dbb_win::stats`'s worker through `stats::start`), or an
/// input of the sampling gate changed (the popover opened or closed, the item was placed on a bar or left one).
pub const WM_APP_STATS: u32 = WM_APP + 0x1C;

static KEYBOARD_PENDING: AtomicBool = AtomicBool::new(false);
static BLUETOOTH_PENDING: AtomicBool = AtomicBool::new(false);
static STATS_PENDING: AtomicBool = AtomicBool::new(false);

/// Posts `msg` unless `flag` says one is queued; a failed post clears the flag again. `counted` runs when one was queued.
fn post_flagged(flag: &AtomicBool, msg: u32, counted: fn()) {
    if !flag.swap(true, Ordering::AcqRel) {
        if post(msg, 0, 0) {
            counted();
        } else {
            flag.store(false, Ordering::Release);
        }
    }
}

/// Posts [`WM_APP_KEYBOARD`] unless one is already queued. Callable from any thread (the keyboard worker's).
pub fn post_keyboard() {
    post_flagged(
        &KEYBOARD_PENDING,
        WM_APP_KEYBOARD,
        crate::trace::keyboard_post,
    );
}

/// The handler calls this first, so a change during the handler queues the next message.
pub fn take_keyboard() {
    KEYBOARD_PENDING.store(false, Ordering::Release);
}

/// Posts [`WM_APP_BLUETOOTH`] unless one is already queued. Callable from any thread (the Bluetooth worker's).
pub fn post_bluetooth() {
    post_flagged(
        &BLUETOOTH_PENDING,
        WM_APP_BLUETOOTH,
        crate::trace::bluetooth_post,
    );
}

/// The handler calls this first, so a change during the handler queues the next message.
pub fn take_bluetooth() {
    BLUETOOTH_PENDING.store(false, Ordering::Release);
}

/// Posts [`WM_APP_STATS`] unless one is already queued. Callable from any thread (the stats worker's, or a popover's).
pub fn post_stats() {
    post_flagged(&STATS_PENDING, WM_APP_STATS, || {});
}

/// The handler calls this first, so a change during the handler queues the next message.
pub fn take_stats() {
    STATS_PENDING.store(false, Ordering::Release);
}

#[cfg(test)]
mod tests;

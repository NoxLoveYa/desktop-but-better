//! The display item's message and timer, and the answers of its confirmation popup (`docs/display-item.md` 6.3, 6.4, 7.3).
//!
//! * [`WM_APP_DISPLAY`]: a display worker changed something the UI reads (a DDC or WMI read or write, a topology, revert
//!   or HDR outcome, a brightness event) or an answer of the confirmation popup waits. The handler is `App::on_display`.
//! * [`TIMER_DISPLAY_REVERT`]: the one-shot that ends the 15 s of "Keep these display settings?".
//! * [`Confirm`]: what the confirmation popup tells the app. It is a post, never a call: the popup's own window procedure
//!   runs inside a handler that has `App` borrowed.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard};

use windows::Win32::UI::WindowsAndMessaging::WM_APP;

use super::{post, post_once};

/// A display worker has news, or the confirmation popup answered (`post_display`, `post_confirm`). Clear of the other ids
/// of this file (1 to 0x18); listed in `APP_MESSAGES`.
pub const WM_APP_DISPLAY: u32 = WM_APP + 0x19;
/// The end of the 15 s the user has to keep a new display mode (`display::REVERT_MS`): a one-shot, armed when the mode was
/// applied and killed when the user answers.
pub const TIMER_DISPLAY_REVERT: usize = 15;

static DISPLAY_PENDING: AtomicBool = AtomicBool::new(false);
static CONFIRMS: Mutex<Vec<Confirm>> = Mutex::new(Vec::new());

/// What the confirmation popup (`popover::display::confirm`) tells the app.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(dead_code)] // first constructor: the confirmation popup (WP7a)
pub enum Confirm {
    /// The Keep button, or Enter: the new mode stays.
    Keep,
    /// The Revert button or Esc: the old mode comes back now.
    Revert,
    /// The popup closed without an answer (an outside click, a focus loss, a display change). The number is the token the
    /// popup was made with (`display::confirm_token`): the app reopens it when it is the current one, and ignores the
    /// close of a popup it replaced itself.
    Dismissed(u64),
}

/// Posts [`WM_APP_DISPLAY`] unless one is already queued. Callable from any thread (the workers' `notify`).
pub fn post_display() {
    post_once(&DISPLAY_PENDING, WM_APP_DISPLAY);
}

/// The handler calls this first, so a change during the handler queues the next message.
pub fn take_display() {
    DISPLAY_PENDING.store(false, Ordering::Release);
}

fn confirms() -> MutexGuard<'static, Vec<Confirm>> {
    CONFIRMS.lock().unwrap_or_else(|e| e.into_inner())
}

/// The confirmation popup's answer. The answers wait for the handler, which takes them in order. Not posted twice for one
/// message: [`post_display`]'s flag is not used, an answer must never be lost to a message that is already queued.
#[allow(dead_code)] // first caller: the confirmation popup (WP7a)
pub fn post_confirm(answer: Confirm) {
    confirms().push(answer);
    post(WM_APP_DISPLAY, 0, 0);
}

/// The answers since the last call, oldest first.
pub fn take_confirms() -> Vec<Confirm> {
    std::mem::take(&mut *confirms())
}

#[cfg(test)]
mod tests;

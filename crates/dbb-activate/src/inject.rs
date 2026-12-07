//! The injected keys of the ladder's last step, and the flag that marks them for a keyboard hook.
//!
//! The keys carry no tag in `dwExtraInfo`: they look like a typed Alt and Ctrl tap. A low-level keyboard hook of this
//! process (the Alt+Tab switcher) must not read them as the user's Alt, though: `SendInput` calls the hooks before it
//! returns, so [`injecting`] is true exactly while the events pass through them, and the hook skips the injected events
//! it sees then (`switcher::rules::is_own_key`). One count, because activations of several windows can overlap.

use std::sync::atomic::{AtomicU32, Ordering};

static INJECTING: AtomicU32 = AtomicU32::new(0);

/// `VK_MENU` and `VK_CONTROL`.
pub const VK_ALT: u16 = 0x12;
pub const VK_CTRL: u16 = 0x11;

/// The sequence of the last step, as `(virtual key, key up)`: Alt down and up (Windows then counts this process as the one
/// that received the last input), Ctrl down and up (so the app in front does not read a lone Alt as "open my menu").
pub const SEQUENCE: [(u16, bool); 4] = [
    (VK_ALT, false),
    (VK_ALT, true),
    (VK_CTRL, false),
    (VK_CTRL, true),
];

/// Some activation is sending its keys now (read by the hook thread).
pub fn injecting() -> bool {
    INJECTING.load(Ordering::SeqCst) > 0
}

/// Marks the keys of one activation as the ladder's own while it lives. Also held by dbb-shell around a call to the
/// admin helper, whose keys pass through dbb-shell's hook too.
#[must_use]
pub struct InjectGuard(());

impl InjectGuard {
    pub fn new() -> Self {
        INJECTING.fetch_add(1, Ordering::SeqCst);
        InjectGuard(())
    }
}

impl Default for InjectGuard {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for InjectGuard {
    fn drop(&mut self) {
        INJECTING.fetch_sub(1, Ordering::SeqCst);
    }
}

#[cfg(test)]
mod tests;

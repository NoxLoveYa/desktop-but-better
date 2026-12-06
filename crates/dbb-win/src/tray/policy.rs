//! Which messages sent to our `Shell_TrayWnd` are forwarded to explorer's.
//!
//! The brief says "every message". Broadcast system messages (`WM_SETTINGCHANGE`, `WM_DISPLAYCHANGE`, ...) already reach
//! explorer's own taskbar as a top-level window, so forwarding them would deliver each twice; our own window messages
//! (create, destroy, paint, timers) are ours. What is left is what an app or shell component *addresses to the
//! taskbar*: `WM_COPYDATA` (tray icons, app bars), `WM_COMMAND`, `WM_SYSCOMMAND`, and the private `WM_USER`..`WM_APP+`
//! range of the window class. Registered (string) messages are counted and named in the log but not forwarded: they
//! are often broadcast, and `TaskbarCreated` itself must never loop back to explorer. If the live run shows a registered
//! message sent only to the taskbar, add it here.

pub const WM_COPYDATA: u32 = 0x004A;
pub const WM_COMMAND: u32 = 0x0111;
pub const WM_SYSCOMMAND: u32 = 0x0112;
pub const WM_USER: u32 = 0x0400;
/// Last message of the `WM_APP` range (`0x8000..=0xBFFF`).
pub const WM_APP_LAST: u32 = 0xBFFF;
/// First registered (`RegisterWindowMessage`) message.
pub const REGISTERED_FIRST: u32 = 0xC000;

/// Forward this message to explorer's tray window?
pub fn should_forward(msg: u32) -> bool {
    matches!(msg, WM_COPYDATA | WM_COMMAND | WM_SYSCOMMAND)
        || (WM_USER..=WM_APP_LAST).contains(&msg)
}

/// Worth a line in the log the first time it is seen (everything that is not plain window housekeeping).
pub fn is_interesting(msg: u32) -> bool {
    msg >= WM_USER || matches!(msg, WM_COPYDATA | WM_COMMAND | WM_SYSCOMMAND)
}

#[cfg(test)]
mod tests;

//! The activation ladder (docs/window-switching.md 2.5), shared by dbb-shell and the elevated admin helper.
//!
//! One escalating way to make a window the foreground window, whoever asks and whatever is in front (a fullscreen game
//! included; owner decision 2026-12-07, `docs/proposals/fullscreen-activation.md` option C):
//!
//! 1. a plain `SetForegroundWindow`;
//! 2. `AttachThreadInput` to the thread of the foreground window, `BringWindowToTop` and `SetForegroundWindow` while
//!    attached, then the detach;
//! 3. one injected key sequence (`SendInput`: Alt down, an unassigned key (VK 0xE8) down and up, Alt up, all tagged
//!    [`LADDER_TAG`]), then a plain `SetForegroundWindow` again.
//!
//! After steps 2 and 3 the caller's thread pauses 1 ms at a time, [`WAIT_TICKS`] times at most, until the foreground
//! window is the target: the return value of `SetForegroundWindow` is not trusted. A minimised target is restored first
//! (`ShowWindowAsync`, never a call that waits on another process; with `SW_RESTORE` only when the activation is
//! entitled, else `SW_SHOWNOACTIVATE`, so a refusal does not flash the taskbar). When every step failed the window is
//! only put on top of the z-order, without activation.
//!
//! [`ladder`] is pure (the calls are the [`ladder::Os`] trait, tested with a fake); `WinOs` makes them. [`inject`] holds
//! the keys, the tag that lets a keyboard hook tell the ladder's own keys from the user's, and the modifiers that stop them.

pub mod inject;
pub mod ladder;

#[cfg(windows)]
mod os;

pub use inject::{Held, LADDER_TAG};
pub use ladder::{
    finish, first, run, Hwnd, Join, Joined, Os, Report, Req, Skip, Step, Way, WAIT_TICKS,
};
#[cfg(windows)]
pub use os::WinOs;

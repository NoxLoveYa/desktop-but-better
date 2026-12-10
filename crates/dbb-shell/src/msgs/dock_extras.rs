//! The messages and timers of the dock extras (`docs/dock-extras.md` 2.4): jump lists, folder stacks, the Recycle Bin, the
//! drop target and the hot corners. The block `WM_APP + 0x84..=0x8F` is reserved for them (the switcher has `0x80..=0x81`,
//! the launcher `0x82..=0x83`). Posted to the app window like the ids of `msgs`; the tables below join the uniqueness tests.

use windows::Win32::UI::WindowsAndMessaging::WM_APP;

/// `dbb-jump` has a jump list answer (the ticket is in `wParam`).
#[allow(dead_code)] // first caller: JL2
pub const WM_APP_JUMP: u32 = WM_APP + 0x84;
/// `dbb-stack` has a folder listing.
#[allow(dead_code)] // first caller: DK2
pub const WM_APP_STACK: u32 = WM_APP + 0x85;
/// The shell's change notification (`SHChangeNotifyRegister`): something changed in the Recycle Bin.
#[allow(dead_code)] // first caller: DK2
pub const WM_APP_BIN_NOTIFY: u32 = WM_APP + 0x86;
/// `dbb-recycle` has a new bin state, or an operation ended.
#[allow(dead_code)] // first caller: DK2
pub const WM_APP_BIN: u32 = WM_APP + 0x87;
/// A corner window's procedure: enter, dwell done, leave or a button (`docs/dock-extras.md` 6.3).
#[allow(dead_code)] // first caller: HC1
pub const WM_APP_CORNER: u32 = WM_APP + 0x88;
/// The drop target has a `DropEvent` (the payload is in a thread-local queue, as `popup` does).
#[allow(dead_code)] // first caller: DK2
pub const WM_APP_DROP: u32 = WM_APP + 0x89;
/// The stack popover closed for a drag: start `ole::drag_paths` on the next turn.
#[allow(dead_code)] // first caller: X9
pub const WM_APP_DRAG_OUT: u32 = WM_APP + 0x8A;

/// The icon menu stops waiting for the jump list (`docs/dock-extras.md` 3.8): a one-shot.
#[allow(dead_code)] // first caller: JL3
pub const TIMER_JUMP_BUDGET: usize = 15;
/// 200 ms of quiet after a folder change, then one new listing of the stack: a one-shot.
#[allow(dead_code)] // first caller: DK2
pub const TIMER_STACK_SETTLE: usize = 16;
/// 300 ms of quiet after a Recycle Bin notification, then one query: a one-shot.
#[allow(dead_code)] // first caller: DK2
pub const TIMER_BIN_SETTLE: usize = 17;

/// The messages above, for the test that compares every id of the app window (`msgs::APP_MESSAGES` holds the rest).
#[cfg(test)]
pub(crate) const APP_MESSAGES: &[(&str, u32)] = &[
    ("dock_extras::WM_APP_JUMP", WM_APP_JUMP),
    ("dock_extras::WM_APP_STACK", WM_APP_STACK),
    ("dock_extras::WM_APP_BIN_NOTIFY", WM_APP_BIN_NOTIFY),
    ("dock_extras::WM_APP_BIN", WM_APP_BIN),
    ("dock_extras::WM_APP_CORNER", WM_APP_CORNER),
    ("dock_extras::WM_APP_DROP", WM_APP_DROP),
    ("dock_extras::WM_APP_DRAG_OUT", WM_APP_DRAG_OUT),
];

/// The timers above, for the test that compares every timer id of the app window (`msgs::APP_TIMERS` holds the rest).
#[cfg(test)]
pub(crate) const APP_TIMERS: &[(&str, usize)] = &[
    ("dock_extras::TIMER_JUMP_BUDGET", TIMER_JUMP_BUDGET),
    ("dock_extras::TIMER_STACK_SETTLE", TIMER_STACK_SETTLE),
    ("dock_extras::TIMER_BIN_SETTLE", TIMER_BIN_SETTLE),
];

//! `ABM_GETTASKBARPOS` (`SHAppBarMessage`), answered by the host while it hosts.
//!
//! Apps choose where their menu opens from the edge the taskbar is on: `SHAppBarMessage(ABM_GETTASKBARPOS)` comes to our
//! window as `WM_COPYDATA` (`dwData` 0, the layout of `dbb_taskbar::os::windows::appbar_wire`). Explorer's own (hidden)
//! taskbar is at the **bottom**, so apps align their menu above the point they were given, which at the top bar is off
//! screen. The answer here is the top bar: `uEdge = ABE_TOP` and `rc` = the strip of the bar on the monitor of the last tray
//! click, else the primary monitor's (`tray::rects::taskbar_place`).
//!
//! The answer is written into the caller's shared copy of its `APPBARDATA`, the way ManagedShell's taskbar service answers
//! (credit in `CREDITS.md`). The direction is the reverse of `appbar::explorer_call`: **the caller** made the block
//! (`SHAllocShared` for the process of the window `FindWindow` returned: ours), so
//!
//! * the block is locked with `SHLockShared(handle, process)`, `process` being the word of the call that names the process
//!   the handle is valid in (ManagedShell's `dwSourceProcessId`), and unlocked; it is never freed here (the caller frees its
//!   own block: `SHFreeShared` would close its handle);
//! * the word must be **this process's id**: shell32 writes it when the caller's `FindWindow` returned our window, so any
//!   other value is a caller (or a program that built the message by hand) naming a process whose handle we must not map;
//! * nothing is locked while this process is elevated (or when that cannot be told): an elevated process must not map
//!   another process's handle on a caller's say-so. The call is left to explorer then, as before;
//! * the memory is checked to hold the 40 bytes, and to be writable, before it is written, and it must look like the
//!   caller's `APPBARDATA` copy: word 0 is 40 (`cbSize`) and word 1 is the `hWnd` of the call's own words. A handle that
//!   maps something else is never written.
//!
//! Every other outcome (a layout we do not know, no bar laid out yet, a lock that fails, a block that is not the call's) is not
//! answered here: the call goes on to explorer, as before, and the reason is logged (rate limited per sender).

use std::ffi::c_void;
use std::sync::OnceLock;

use dbb_taskbar::os::windows::appbar_wire::{answer_taskbar_pos, parse_wire, WIRE_ABD_SIZE};
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Security::{GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY};
use windows::Win32::System::Memory::{
    VirtualQuery, MEMORY_BASIC_INFORMATION, PAGE_EXECUTE_READWRITE, PAGE_EXECUTE_WRITECOPY,
    PAGE_READWRITE, PAGE_WRITECOPY,
};
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use windows::Win32::UI::Shell::{SHLockShared, SHUnlockShared, ABE_TOP, ABM_GETTASKBARPOS};

use dbb_win::tray::trace::Kind;

use super::forward::calls::allowed;
use crate::tray::rects::{self, Place};

/// Why a call is left to explorer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Leave {
    /// Not an `ABM_GETTASKBARPOS` of the layout we know: nothing to say about it.
    NotOurs,
    /// No usable shared block in the call.
    NoBlock,
    /// The handle is said to be valid in another process than ours: shell32 never writes that when the caller reached our
    /// window, so the call is not one we may lock the block of.
    OtherProcess,
    /// The caller is dbb itself (a Windows component running in our process asked, for example after a dock click). The top
    /// bar strip is for the apps whose menus hang from it; to our own process it would be a taskbar of 29 px at the top, so
    /// explorer answers what it would have answered before the host existed.
    OwnProcess,
    /// This process is elevated (or cannot tell): it locks no block of anyone.
    Elevated,
    /// No bar has been laid out: there is no top bar to report.
    NoBar,
}

/// What to do with a call.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Plan {
    /// Write the edge and the rectangle into the block `shared` (valid in `process`).
    Answer {
        shared: u64,
        process: u32,
        /// The `hWnd` the call itself carries: word 1 of the block must be the same.
        hwnd: u32,
        edge: u32,
        rc: (i32, i32, i32, i32),
    },
    Leave(Leave),
}

/// The decision, from the bytes of the call, this process's id (`own_pid`), the process that made the call (`sender`: the
/// process of the window it came from, 0 when that is not known), the elevation and the bar to report (pure).
pub(super) fn plan(
    bytes: &[u8],
    own_pid: u32,
    sender: u32,
    elevated: bool,
    place: Option<Place>,
) -> Plan {
    let Some(call) = parse_wire(bytes).filter(|c| c.message == ABM_GETTASKBARPOS) else {
        return Plan::Leave(Leave::NotOurs);
    };
    if sender == own_pid {
        return Plan::Leave(Leave::OwnProcess);
    }
    if call.shared == 0 || call.process == 0 {
        return Plan::Leave(Leave::NoBlock);
    }
    if call.process != own_pid {
        return Plan::Leave(Leave::OtherProcess);
    }
    if elevated {
        return Plan::Leave(Leave::Elevated);
    }
    let Some(place) = place else {
        return Plan::Leave(Leave::NoBar);
    };
    let s = place.strip;
    Plan::Answer {
        shared: call.shared,
        process: call.process,
        hwnd: call.hwnd,
        edge: ABE_TOP,
        rc: (s.left, s.top, s.right, s.bottom),
    }
}

/// Whether `size` bytes at `at` fit in the region that starts at `base` and is `region` bytes long, and the pages are
/// writable (`protect`: `PAGE_*`).
pub(super) fn fits(at: usize, size: usize, base: usize, region: usize, protect: u32) -> bool {
    const WRITABLE: [u32; 4] = [
        PAGE_READWRITE.0,
        PAGE_WRITECOPY.0,
        PAGE_EXECUTE_READWRITE.0,
        PAGE_EXECUTE_WRITECOPY.0,
    ];
    at >= base
        && at
            .checked_add(size)
            .zip(base.checked_add(region))
            .is_some_and(|(end, limit)| end <= limit)
        && WRITABLE.contains(&protect)
}

/// Whether this process runs elevated. `true` when it cannot be told: the safe answer is not to lock anything.
pub(super) fn own_elevated() -> bool {
    static ELEVATED: OnceLock<bool> = OnceLock::new();
    *ELEVATED.get_or_init(|| {
        let mut token = HANDLE::default();
        let mut elevation = TOKEN_ELEVATION::default();
        let mut got = 0u32;
        // SAFETY: plain calls on this process; the token is closed here; the buffer is a live local of the size given.
        unsafe {
            if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_err() {
                return true;
            }
            let read = GetTokenInformation(
                token,
                TokenElevation,
                Some(&mut elevation as *mut _ as *mut c_void),
                size_of::<TOKEN_ELEVATION>() as u32,
                &mut got,
            );
            let _ = CloseHandle(token);
            read.is_err() || elevation.TokenIsElevated != 0
        }
    })
}

/// Whether `block` (the 40 bytes of a caller's shared `APPBARDATA`, as words) is the copy of the call that carried `hwnd`:
/// `cbSize` (word 0) is 40 and `hWnd` (word 1) is the call's own. The call's `hWnd` is what the caller put in the message
/// words; a handle that maps something else (another program's data, a block the caller does not own) fails this.
pub(super) fn block_is_the_calls(block: &[u32; WIRE_ABD_SIZE / 4], hwnd: u32) -> bool {
    block[0] as usize == WIRE_ABD_SIZE && block[1] == hwnd
}

/// Why the answer was not written into the block.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NotWritten {
    /// `SHLockShared` gave nothing.
    NoLock,
    /// The memory is too short or not writable.
    NoRoom,
    /// The memory is not the call's `APPBARDATA` ([`block_is_the_calls`]).
    NotTheCalls,
}

/// Writes the answer into the caller's block; the block is left as it was when it cannot be locked, does not hold the 40 bytes,
/// or is not the copy of this call's data.
fn write_block(
    shared: u64,
    process: u32,
    hwnd: u32,
    edge: u32,
    rc: (i32, i32, i32, i32),
) -> Result<(), NotWritten> {
    let handle = HANDLE(shared as usize as *mut c_void);
    // SAFETY: `SHLockShared` maps the caller's block (null when it cannot); the region is checked to hold the 40 bytes and to
    // be writable before they are read or written (unaligned accesses: the block's offset is not ours to assume); the mapping
    // is unlocked on every path and the block is not freed (the caller owns it).
    unsafe {
        let p = SHLockShared(handle, process);
        if p.is_null() {
            return Err(NotWritten::NoLock);
        }
        let mut info = MEMORY_BASIC_INFORMATION::default();
        let known = VirtualQuery(Some(p), &mut info, size_of::<MEMORY_BASIC_INFORMATION>()) != 0;
        let room = known
            && fits(
                p as usize,
                WIRE_ABD_SIZE,
                info.BaseAddress as usize,
                info.RegionSize,
                info.Protect.0,
            );
        let result = if room {
            let words = p as *mut [u32; WIRE_ABD_SIZE / 4];
            let mut copy = words.read_unaligned();
            if block_is_the_calls(&copy, hwnd) {
                answer_taskbar_pos(&mut copy, edge, rc);
                words.write_unaligned(copy);
                Ok(())
            } else {
                Err(NotWritten::NotTheCalls)
            }
        } else {
            Err(NotWritten::NoRoom)
        };
        let _ = SHUnlockShared(p);
        result
    }
}

/// The reply to a `WM_COPYDATA` of `dwData` 0 (`bytes`: its 64 bytes; `sender`: the process of its window, for the log):
/// `Some(1)` (`TRUE`) when it was an `ABM_GETTASKBARPOS` and the block now holds the top bar's edge and rectangle, `None`
/// when the call is left to explorer.
pub(super) fn answer(bytes: &[u8], sender: u32) -> Option<isize> {
    let own = std::process::id();
    // The sender window is the call's `hWnd` for most callers, but a caller may name any window (or none) there: the call
    // is ours when either window belongs to this process.
    let caller = parse_wire(bytes).map_or(0, |c| super::pid_of(c.hwnd as i32 as isize));
    let sender_pid = if caller == own { own } else { sender };
    let decision = plan(
        bytes,
        own,
        sender_pid,
        own_elevated(),
        rects::taskbar_place(),
    );
    if decision == Plan::Leave(Leave::NotOurs) {
        return None;
    }
    // Apps ask on every menu: one line per call would fill the log (per sender, like the call log).
    let log = allowed(sender, Kind::Structural);
    match decision {
        Plan::Leave(why) => {
            if log {
                log::info!(
                    "tray host: ABM_GETTASKBARPOS from pid {sender} goes to explorer ({why:?}; its process word {})",
                    parse_wire(bytes).map_or(0, |c| c.process)
                );
            }
            None
        }
        Plan::Answer {
            shared,
            process,
            hwnd,
            edge,
            rc,
        } => match write_block(shared, process, hwnd, edge, rc) {
            Ok(()) => {
                if log {
                    log::info!(
                        "tray host: ABM_GETTASKBARPOS from pid {sender} answered: top edge, rc {rc:?}"
                    );
                }
                Some(1)
            }
            Err(why) => {
                if log {
                    log::warn!(
                        "tray host: ABM_GETTASKBARPOS from pid {sender}: the shared block {shared:#x} (valid in process {process}) was not written ({why:?}); explorer answers"
                    );
                }
                None
            }
        },
    }
}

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
//! * nothing is locked while this process is elevated (or when that cannot be told): the word names a process the caller
//!   chose, and an elevated process must not map another process's handle on its say-so. The call is left to explorer then,
//!   as before;
//! * the memory is checked to hold the 40 bytes, and to be writable, before it is written.
//!
//! Every other outcome (a layout we do not know, no bar laid out yet, a lock that fails) is not answered here: the call goes on
//! to explorer, as before, and the reason is logged.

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

use crate::tray::rects::{self, Place};

/// Why a call is left to explorer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Leave {
    /// Not an `ABM_GETTASKBARPOS` of the layout we know: nothing to say about it.
    NotOurs,
    /// No usable shared block in the call.
    NoBlock,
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
        edge: u32,
        rc: (i32, i32, i32, i32),
    },
    Leave(Leave),
}

/// The decision, from the bytes of the call, this process's elevation and the bar to report (pure).
pub(super) fn plan(bytes: &[u8], elevated: bool, place: Option<Place>) -> Plan {
    let Some(call) = parse_wire(bytes).filter(|c| c.message == ABM_GETTASKBARPOS) else {
        return Plan::Leave(Leave::NotOurs);
    };
    if call.shared == 0 || call.process == 0 {
        return Plan::Leave(Leave::NoBlock);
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

/// Writes the answer into the caller's block. `false` when the block cannot be locked or does not hold the 40 bytes.
fn write_block(shared: u64, process: u32, edge: u32, rc: (i32, i32, i32, i32)) -> bool {
    let handle = HANDLE(shared as usize as *mut c_void);
    // SAFETY: `SHLockShared` maps the caller's block (null when it cannot); the region is checked to hold the 40 bytes and to
    // be writable before they are written (unaligned accesses: the block's offset is not ours to assume); the mapping is
    // unlocked on every path and the block is not freed (the caller owns it).
    unsafe {
        let p = SHLockShared(handle, process);
        if p.is_null() {
            return false;
        }
        let mut info = MEMORY_BASIC_INFORMATION::default();
        let known = VirtualQuery(Some(p), &mut info, size_of::<MEMORY_BASIC_INFORMATION>()) != 0;
        let ok = known
            && fits(
                p as usize,
                WIRE_ABD_SIZE,
                info.BaseAddress as usize,
                info.RegionSize,
                info.Protect.0,
            );
        if ok {
            let words = p as *mut [u32; WIRE_ABD_SIZE / 4];
            let mut copy = words.read_unaligned();
            answer_taskbar_pos(&mut copy, edge, rc);
            words.write_unaligned(copy);
        }
        let _ = SHUnlockShared(p);
        ok
    }
}

/// The reply to a `WM_COPYDATA` of `dwData` 0 (`bytes`: its 64 bytes; `sender`: the process of its window, for the log):
/// `Some(1)` (`TRUE`) when it was an `ABM_GETTASKBARPOS` and the block now holds the top bar's edge and rectangle, `None`
/// when the call is left to explorer.
pub(super) fn answer(bytes: &[u8], sender: u32) -> Option<isize> {
    match plan(bytes, own_elevated(), rects::taskbar_place()) {
        Plan::Leave(Leave::NotOurs) => None,
        Plan::Leave(why) => {
            log::info!("tray host: ABM_GETTASKBARPOS from pid {sender} goes to explorer ({why:?})");
            None
        }
        Plan::Answer {
            shared,
            process,
            edge,
            rc,
        } => {
            if write_block(shared, process, edge, rc) {
                log::info!(
                    "tray host: ABM_GETTASKBARPOS from pid {sender} answered: top edge, rc {rc:?}"
                );
                Some(1)
            } else {
                log::warn!(
                    "tray host: ABM_GETTASKBARPOS from pid {sender}: the shared block {shared:#x} (valid in process {process}) could not be written; explorer answers"
                );
                None
            }
        }
    }
}

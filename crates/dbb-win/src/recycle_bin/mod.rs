//! The Recycle Bin (`docs/dock-extras.md` 5): its state, its change notifications, the delete and empty calls, and the
//! icon locations of its two states.
//!
//! * [`query`] reads the item count and size of all drives' bins (read-only; it walks every bin, so call it on a worker).
//! * [`notify`]: [`register`] and [`notification_event`] for the shell's change notifications.
//! * [`icon_key`]: [`IconKeyWatch`], a registry watch on the key Explorer rewrites when the bin turns full or empty.
//! * [`ops`]: [`recycle`] (`IFileOperation`), [`empty`] (`SHEmptyRecycleBinW`) and the pure [`op_flags`].
//! * [`icon`]: [`default_icons`], the `empty` and `full` icon locations.
//!
//! Everything here is blocking and needs no window; [`recycle`] and [`empty`] show Windows' own dialogs and need an
//! apartment the caller initialised (the `dbb-recycle` STA worker).

mod icon;
mod icon_key;
mod notify;
mod ops;

#[cfg(test)]
mod tests;

use windows::{
    core::PCWSTR,
    Win32::UI::Shell::{SHQueryRecycleBinW, SHQUERYRBINFO},
};

pub use icon::{default_icons, parse_location, BinIcons, IconLocation};
pub use icon_key::IconKeyWatch;
pub use notify::{is_bin_event, notification_event, register, Registration};
pub use ops::{empty, is_in_bin, op_flags, recycle, recycle_confirmation_off, RecycleOutcome};

/// What the bins of all drives hold.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BinState {
    /// Items in the bins.
    pub items: i64,
    /// Bytes the items take.
    pub bytes: i64,
}

impl BinState {
    /// The icon state: full when anything is in a bin.
    pub fn is_full(self) -> bool {
        self.items > 0
    }
}

/// Reads the state of all drives' bins (`SHQueryRecycleBinW(None, ..)`). Read-only; can take tens of milliseconds with
/// many items, so call it on a worker.
pub fn query() -> Result<BinState, String> {
    let mut info = SHQUERYRBINFO {
        cbSize: size_of::<SHQUERYRBINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: `info` is a `SHQUERYRBINFO` with `cbSize` set; a null root path means all drives.
    unsafe { SHQueryRecycleBinW(PCWSTR::null(), &mut info) }
        .map_err(|e| format!("SHQueryRecycleBinW: {e}"))?;
    Ok(BinState {
        items: info.i64NumItems,
        bytes: info.i64Size,
    })
}

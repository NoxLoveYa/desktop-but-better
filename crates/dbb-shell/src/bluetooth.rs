//! The Bluetooth item's logic that is not drawing (`docs/status-items-extra.md` 5): which glyph a state gets, and the service
//! that tells the app when the radio or a device changed.
//!
//! The work is `dbb_win::bluetooth` (one worker that blocks until the system reports a change). Here [`start`] hands it the
//! function that posts [`crate::msgs::WM_APP_BLUETOOTH`]; nothing runs in between.

use dbb_win::{
    bluetooth::{RadioState, State},
    glyph::Glyph,
};

/// The glyph of the item for `state`: the rune crossed out while the radio is off (or cannot be switched on), the rune
/// between two dots while a paired device is connected, the plain rune otherwise (also while the first read is pending or the
/// service does not answer). `None`: no adapter, no item.
pub fn glyph_for(state: &State) -> Option<Glyph> {
    if !state.available {
        return None;
    }
    Some(match state.radio {
        RadioState::Off | RadioState::Disabled => Glyph::BluetoothOff,
        RadioState::On if state.any_connected() => Glyph::BluetoothConnected,
        RadioState::On | RadioState::Unknown => Glyph::Bluetooth,
    })
}

/// Starts the Bluetooth service; its changes post `WM_APP_BLUETOOTH` to the app window. Harmless when it runs already.
pub fn start() {
    if let Err(e) = dbb_win::bluetooth::start(crate::msgs::post_bluetooth) {
        log::warn!("bluetooth: {e}; the item is not shown");
    }
}

/// Stops the Bluetooth service (the setting went off, or the UI leaves).
pub fn stop() {
    dbb_win::bluetooth::stop();
}

#[cfg(test)]
mod tests;

//! The Bluetooth item's logic that is not drawing (`docs/status-items-extra.md` 5): which glyph a state gets, and the service
//! that tells the app when the radio or a device changed.
//!
//! The work is `dbb_win::bluetooth` (one worker that blocks until the system reports a change). Here [`start`] hands it the
//! function that posts [`crate::msgs::WM_APP_BLUETOOTH`]; nothing runs in between.

use dbb_win::{
    bluetooth::{order, Access, Device, Kind, Link, RadioState, State},
    glyph::Glyph,
};

/// The most device rows the popover lists.
pub const MAX_ROWS: usize = 8;
/// What a device row without a button, a failed connect and "Bluetooth settings…" open.
pub const SETTINGS_PAGE: &str = "ms-settings:bluetooth";

pub const CONNECTING: &str = "Connecting…";
pub const DISCONNECTING: &str = "Disconnecting…";
pub const CONNECT_FAILED: &str = "Couldn't connect";
pub const CONNECTED: &str = "Connected";
pub const NOT_CONNECTED: &str = "Not connected";

/// What the button at the right end of an audio device's row does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Connect,
    Disconnect,
    /// After a failed connect or disconnect: opens the Bluetooth page of the Settings app.
    Settings,
}

impl Button {
    pub const ALL: [Button; 3] = [Button::Connect, Button::Disconnect, Button::Settings];

    pub const fn label(self) -> &'static str {
        match self {
            Button::Connect => "Connect",
            Button::Disconnect => "Disconnect",
            Button::Settings => "Settings…",
        }
    }
}

/// The state the popover shows: devices in the popover's order (connected first, then by name), at most [`MAX_ROWS`], and
/// none unless the radio is on.
pub fn capped(mut state: State) -> State {
    if state.radio != RadioState::On {
        state.devices.clear();
    }
    order(&mut state.devices);
    state.devices.truncate(MAX_ROWS);
    state
}

/// The glyph of a device row.
pub fn kind_glyph(kind: Kind) -> Glyph {
    match kind {
        Kind::Headphones => Glyph::Headphones,
        Kind::Keyboard => Glyph::KeyboardDevice,
        Kind::Mouse => Glyph::Mouse,
        Kind::Gamepad => Glyph::Gamepad,
        Kind::Phone => Glyph::Phone,
        Kind::Other => Glyph::DeviceOther,
    }
}

/// The name of a row: the device's, or its kind when the system gave none.
pub fn device_label(d: &Device) -> String {
    if !d.name.trim().is_empty() {
        return d.name.clone();
    }
    match d.kind {
        Kind::Headphones => "Headphones",
        Kind::Keyboard => "Keyboard",
        Kind::Mouse => "Mouse",
        Kind::Gamepad => "Controller",
        Kind::Phone => "Phone",
        Kind::Other => "Bluetooth device",
    }
    .to_string()
}

/// The dim second line of a row: "Connected · 80 %", "Connected", "Not connected", or what a connect is doing.
pub fn detail(d: &Device) -> String {
    match d.link {
        Link::Connecting => CONNECTING.into(),
        Link::Disconnecting => DISCONNECTING.into(),
        Link::Failed => CONNECT_FAILED.into(),
        Link::Idle => match (d.connected, d.battery) {
            (true, Some(level)) => format!("{CONNECTED} · {level} %"),
            (true, None) => CONNECTED.into(),
            (false, _) => NOT_CONNECTED.into(),
        },
    }
}

/// The button of a row: only a device with an audio endpoint has one, none while a request runs. `failed_before`: a
/// request for this device failed (and nothing has worked since): the button leads to the Settings app then.
pub fn button_of(d: &Device, failed_before: bool) -> Option<Button> {
    if !d.audio || matches!(d.link, Link::Connecting | Link::Disconnecting) {
        return None;
    }
    Some(if d.link == Link::Failed || failed_before {
        Button::Settings
    } else if d.connected {
        Button::Disconnect
    } else {
        Button::Connect
    })
}

/// The radio is on (what the switch shows when nothing was asked).
pub fn radio_on(state: &State) -> bool {
    state.radio == RadioState::On
}

/// The switch can be pressed: the radio is on or off (not airplane mode, not still unknown) and the system lets this
/// process switch it.
pub fn switch_enabled(state: &State) -> bool {
    matches!(state.radio, RadioState::On | RadioState::Off) && state.access != Access::Denied
}

/// The one dim line that stands where the device rows would be, when there are none to list.
pub fn status_line(state: &State) -> Option<&'static str> {
    match state.radio {
        RadioState::Disabled => Some("Off (airplane mode)"),
        RadioState::Off if state.access == Access::Denied => Some("Turn on in Bluetooth settings"),
        RadioState::Off => Some("Bluetooth is off"),
        RadioState::Unknown => Some("Waiting for Bluetooth…"),
        RadioState::On if state.devices.is_empty() => Some("No paired devices"),
        RadioState::On => None,
    }
}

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

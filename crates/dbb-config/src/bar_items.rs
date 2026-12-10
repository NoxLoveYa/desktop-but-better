//! The two top-bar item types of the settings: the per-monitor tray state and the per-element glass plates.

/// `top_bar.tray_expanded`: whether each monitor's bar shows the tray icons, keyed by the monitor's device name
/// (`\\.\DISPLAY1`, as every per-monitor value of the shell). In the file it is an object (`"\\\\.\\DISPLAY1": true`, and
/// `"*"` for the default of the monitors that are not listed), or the single bool of an older file, which is the default
/// of every monitor.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TrayExpanded {
    /// The value of a monitor that has no entry of its own (false unless a file from before the per-monitor state said true).
    pub default: bool,
    pub monitors: std::collections::BTreeMap<String, bool>,
}

impl TrayExpanded {
    /// Whether the bar of `device` shows its icons.
    pub fn get(&self, device: &str) -> bool {
        self.monitors.get(device).copied().unwrap_or(self.default)
    }

    /// Sets `device`'s own entry. An entry that says what the default already says is dropped, so the file stays as small as
    /// the choices are.
    pub fn set(&mut self, device: &str, value: bool) {
        if value == self.default {
            self.monitors.remove(device);
        } else {
            self.monitors.insert(device.to_string(), value);
        }
    }
}

/// `top_bar.item_background.*`: which elements of the top bar get their own rounded glass plate (all off by default). The
/// plates are made in the current `glass.mode` and share `top_bar.background_opacity` with the full-width strip.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ItemBackground {
    /// The Windows glyph.
    pub windows: bool,
    /// The app name and the window title, as one plate.
    pub app: bool,
    pub clock: bool,
    /// The tray chevron.
    pub tray: bool,
    /// The display icon.
    pub display: bool,
    pub volume: bool,
    pub network: bool,
    /// The battery glyph and its percentage.
    pub battery: bool,
    pub bell: bool,
    /// The media item.
    pub media: bool,
    pub keyboard: bool,
    pub bluetooth: bool,
    /// The system stats item.
    pub stats: bool,
    /// The microphone item.
    pub microphone: bool,
}

impl ItemBackground {
    /// At least one element has a plate.
    pub fn any(&self) -> bool {
        self.windows
            || self.app
            || self.clock
            || self.tray
            || self.display
            || self.volume
            || self.network
            || self.battery
            || self.bell
            || self.media
            || self.keyboard
            || self.bluetooth
            || self.stats
            || self.microphone
    }
}

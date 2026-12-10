//! The top-bar item type of the settings: the per-monitor tray state.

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

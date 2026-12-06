//! What a popup window needs to know to refract (docs/shell-design.md 5.3): the facts the app knows and the popup does
//! not, kept for the thread. The popup windows are `GlassWindow`s and run the same mode machine as the bars; the host
//! (`popup::Host`) only feeds them: the setting and the environment, the monitor each window is on and whether a
//! fullscreen app runs there, and which windows of ours never show in a backdrop. Pure: no window, no clock.

use dbb_win::monitor::MonitorInfo;

/// What the app tells the popups, as `App::sync_refraction` has it for the bars.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Facts {
    /// `glass.mode` is `refraction`.
    pub setting: bool,
    /// Transparency effects on, no high contrast, no energy saver (`Env::refraction_ok`).
    pub env_ok: bool,
    /// Every monitor by device name (`\\.\DISPLAY1`).
    pub monitors: Vec<(String, MonitorInfo)>,
    /// The devices with a fullscreen app that hides the bars.
    pub fullscreen: Vec<String>,
}

/// What one popup window gets of the facts, for the monitor it is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Place {
    pub monitor: Option<MonitorInfo>,
    /// A fullscreen app covers that monitor: the window shows option B.
    pub fullscreen: bool,
}

impl Facts {
    /// The monitor and the fullscreen state of `device`. A device the app does not list (a monitor that was just
    /// plugged, one that is gone) has no monitor: the window stays option B until the app says.
    pub fn place(&self, device: Option<&str>) -> Place {
        let Some(device) = device else {
            return Place {
                monitor: None,
                fullscreen: false,
            };
        };
        let monitor = self
            .monitors
            .iter()
            .find(|(d, _)| d == device)
            .map(|(_, m)| *m);
        Place {
            monitor,
            fullscreen: self.fullscreen.iter().any(|d| d == device),
        }
    }

    /// What a parked popup window keeps its capture session for: the setting, the environment and the monitors. When one
    /// of them changes the session may not serve the next popup (refraction off, another monitor layout): the pool is
    /// released. Fullscreen apps pause a source, they do not end it.
    pub fn keeps_pool(&self, newer: &Facts) -> bool {
        newer.setting && newer.env_ok && self.monitors == newer.monitors
    }
}

#[cfg(test)]
mod tests;

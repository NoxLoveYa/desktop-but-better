//! `motion.fps_ratio`: the frame-rate limit of the animations of the dock and the top bar, per monitor, as a ratio of that
//! monitor's refresh rate (`docs/shell-design.md` 7, `docs/visual-design.md` 1).

use std::collections::BTreeMap;

use crate::range;

/// `motion.fps_ratio`: for each monitor (keyed by its device name, `\\.\DISPLAY1`, as every per-monitor value of the
/// shell) the share of its refresh rate that the animations may draw: 0.25 to 1.0, default 0.5 (half; never below
/// [`MIN_FPS`] frames a second, see [`target_fps`]). 1.0 is one frame per refresh of that monitor. In the file it is
/// an object (`"\\\\.\\DISPLAY1": 0.5`, and `"*"` for the monitors that are not listed); a single number is read as the
/// value of every monitor.
#[derive(Clone, Debug, PartialEq)]
pub struct FpsRatio {
    /// The value of a monitor that has no entry of its own.
    pub default: f32,
    pub monitors: BTreeMap<String, f32>,
}

impl Default for FpsRatio {
    fn default() -> Self {
        Self {
            default: range::MOTION_FPS_RATIO.default as f32,
            monitors: BTreeMap::new(),
        }
    }
}

/// `ratio` clamped to its range; NaN is the default.
pub fn clamp_ratio(ratio: f64) -> f64 {
    let r = range::MOTION_FPS_RATIO;
    if ratio.is_nan() {
        r.default
    } else {
        ratio.clamp(r.min, r.max)
    }
}

/// The refresh rate assumed when the system does not say (0): the shell and the settings app both use it.
pub const ASSUMED_REFRESH_HZ: u32 = 60;

/// `hz`, or [`ASSUMED_REFRESH_HZ`] when it is 0 (not known).
pub fn refresh_or_assumed(hz: u32) -> u32 {
    if hz == 0 {
        ASSUMED_REFRESH_HZ
    } else {
        hz
    }
}

/// The animations never draw fewer frames a second than this, whatever the ratio (a 60 Hz monitor draws one frame per
/// refresh).
pub const MIN_FPS: f64 = 60.0;

/// The frames per second a ratio allows on a display of `refresh_hz`: `ratio x refresh rate`, never below [`MIN_FPS`]
/// and never above the refresh rate itself (ratio 1, or a floor that reaches it: 60 Hz and below, is one frame per
/// refresh, not unlimited). `None` for a refresh rate of 0 (a monitor that is gone). A caller whose display does not
/// report its rate passes [`refresh_or_assumed`] first, so the limit is the same everywhere.
pub fn target_fps(ratio: f32, refresh_hz: u32) -> Option<f64> {
    if refresh_hz == 0 {
        return None;
    }
    let hz = f64::from(refresh_hz);
    Some((f64::from(ratio) * hz).max(MIN_FPS).min(hz))
}

/// The ratio the frame limit uses on a display of `refresh_hz`: [`target_fps`] as a share of the refresh rate, 1 when
/// there is none.
pub fn effective_ratio(ratio: f32, refresh_hz: u32) -> f32 {
    target_fps(ratio, refresh_hz).map_or(1.0, |fps| (fps / f64::from(refresh_hz)) as f32)
}

impl FpsRatio {
    /// The ratio of `device`.
    pub fn get(&self, device: &str) -> f32 {
        self.monitors.get(device).copied().unwrap_or(self.default)
    }

    /// Sets `device`'s own entry, clamped to the range. An entry that says what the default already says is dropped, so
    /// the file stays as small as the choices are.
    pub fn set(&mut self, device: &str, ratio: f32) {
        let ratio = clamp_ratio(f64::from(ratio)) as f32;
        if ratio == self.default {
            self.monitors.remove(device);
        } else {
            self.monitors.insert(device.to_string(), ratio);
        }
    }
}

#[cfg(test)]
mod tests;

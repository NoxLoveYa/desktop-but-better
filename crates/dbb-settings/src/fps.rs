//! The "Animation frame rate" card of Appearance > Motion (`motion.fps_ratio`): one slider per connected monitor, set as a
//! share of that monitor's refresh rate. Pure: the monitor list comes from `displays.rs`, the card is drawn by
//! `ui/widgets/frame_rate.rs`.

use dbb_config::{range, refresh_or_assumed, target_fps, FpsRatio};

/// One connected monitor, as the card lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Display {
    /// The device name the file keys the monitor by (`\\.\DISPLAY1`).
    pub device: String,
    /// The refresh rate in Hz, 0 when the system does not say.
    pub refresh_hz: u32,
    pub primary: bool,
}

/// The slider's range, in percent.
pub fn percent_range() -> std::ops::RangeInclusive<f64> {
    let r = range::MOTION_FPS_RATIO;
    (r.min * 100.0).round()..=(r.max * 100.0).round()
}

/// The slider's step, in percent.
pub const STEP_PERCENT: f64 = 5.0;

/// The number in a device name (`\\.\DISPLAY2` is 2).
pub fn number(device: &str) -> Option<u32> {
    let digits: String = device
        .chars()
        .rev()
        .take_while(char::is_ascii_digit)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    digits.parse().ok()
}

/// The monitors in the order of their numbers (a device without one goes last, by name).
pub fn sorted(mut list: Vec<Display>) -> Vec<Display> {
    list.sort_by(|a, b| {
        let key = |d: &Display| (number(&d.device).unwrap_or(u32::MAX), d.device.clone());
        key(a).cmp(&key(b))
    });
    list
}

/// What a row is called: `Monitor 2`, with `(primary)` for the main one.
pub fn label(d: &Display) -> String {
    let base = number(&d.device).map_or_else(|| d.device.clone(), |n| format!("Monitor {n}"));
    if d.primary {
        format!("{base} (primary)")
    } else {
        base
    }
}

/// The second line of a row: the device name and the refresh rate.
pub fn detail(d: &Display) -> String {
    if d.refresh_hz == 0 {
        format!("{} \u{b7} refresh rate unknown", d.device)
    } else {
        format!("{} \u{b7} {} Hz", d.device, d.refresh_hz)
    }
}

/// A ratio as the slider's percent.
pub fn percent(ratio: f32) -> f64 {
    (f64::from(ratio) * 100.0).round()
}

/// The slider's percent as a ratio.
pub fn ratio_of_percent(percent: f64) -> f32 {
    (percent / 100.0) as f32
}

/// The value next to the slider: `50 % · 140 fps of 279 Hz`. A display that does not report its rate is taken as 60 Hz,
/// as the shell does: `50 % · 30 fps of 60 Hz (assumed)`.
pub fn value_text(ratio: f32, refresh_hz: u32) -> String {
    let pct = percent(ratio);
    let hz = refresh_or_assumed(refresh_hz);
    let assumed = if refresh_hz == 0 { " (assumed)" } else { "" };
    let fps = target_fps(ratio, hz).map_or(f64::from(hz), f64::round);
    format!("{pct} % \u{b7} {fps} fps of {hz} Hz{assumed}")
}

/// `ratios` with `device` set to the slider's `percent` (the other monitors, connected or not, keep what they have).
pub fn with_percent(ratios: &FpsRatio, device: &str, percent: f64) -> FpsRatio {
    let mut next = ratios.clone();
    next.set(device, ratio_of_percent(percent));
    next
}

#[cfg(test)]
mod tests;

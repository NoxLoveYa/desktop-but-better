//! The battery status item's logic that is not drawing (`docs/visual-design.md` 4): which glyph and text the bar item
//! gets, the texts of the popover, and the service that follows the power mode.
//!
//! The item exists only on a machine with a battery (`BatteryFlag` 128 means none). The state is read from
//! `dbb_win::power::status` when something told us it changed: the level, the power source and the energy saver arrive as
//! `WM_POWERBROADCAST` messages (`refraction_triggers`), the effective power mode through a system callback that posts
//! [`crate::msgs::WM_APP_BATTERY`]. Nothing runs in between: no timer, no worker.
//!
//! # What the glyph says
//!
//! Charging: the battery with a bolt, filled to the level. On mains power but not charging (full, or held by a charge
//! limit): a full battery with a plug. On the battery: the fill in fifths (up to 20 % one fifth, up to 40 % two, ...), and
//! at 10 % and under an empty outline with an exclamation mark. The glyphs are one colour like the rest of the bar.
//!
//! # What is not here
//!
//! The time until the battery is full: `GetSystemPowerStatus` does not give it (the battery driver does, through
//! IOCTLs this item does not use), so a charging battery says "Charging". Changing the power mode: Windows has no
//! documented call for it (`PowerSetActiveOverlayScheme` is undocumented), so the popover shows the mode and links to the
//! Settings app's power page.

use std::sync::atomic::{AtomicBool, Ordering};

use dbb_win::{
    glyph::Glyph,
    power::{Mode, Status},
};

/// What the bar shows for the battery: the glyph and the percentage beside it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub glyph: Glyph,
    pub text: String,
}

/// The bar item for `status`; `None` (no item) on a machine without a battery or when the level is not known.
pub fn item_for(status: &Status) -> Option<Item> {
    let percent = status.percent.filter(|_| status.present)?;
    Some(Item {
        glyph: glyph_of(status, percent),
        text: format!("{percent}%"),
    })
}

/// The glyph of the item (see the module docs); `None` as for [`item_for`].
pub fn glyph_for(status: &Status) -> Option<Glyph> {
    status
        .percent
        .filter(|_| status.present)
        .map(|p| glyph_of(status, p))
}

fn glyph_of(status: &Status, percent: u8) -> Glyph {
    let steps = fifths(percent);
    if status.charging {
        return [
            Glyph::BatteryCharging1,
            Glyph::BatteryCharging2,
            Glyph::BatteryCharging3,
            Glyph::BatteryCharging4,
            Glyph::BatteryCharging5,
        ][steps - 1];
    }
    if status.ac_online == Some(true) {
        return Glyph::BatteryPlugged;
    }
    if percent <= CRITICAL_PERCENT {
        return Glyph::BatteryCritical;
    }
    [
        Glyph::Battery1,
        Glyph::Battery2,
        Glyph::Battery3,
        Glyph::Battery4,
        Glyph::Battery5,
    ][steps - 1]
}

/// The level at and under which a battery that is not charging shows the alert glyph. (Up to 20 % the fill is down to
/// its first fifth: "low".)
const CRITICAL_PERCENT: u8 = 10;

/// The fill in fifths, 1 to 5: up to 20 % one, up to 40 % two, up to 100 % five. Never 0 (the outline alone is the alert
/// glyph).
fn fifths(percent: u8) -> usize {
    (usize::from(percent.min(100)).div_ceil(20)).clamp(1, 5)
}

/// The first line of the popover: the percentage.
pub fn title(status: &Status) -> String {
    status
        .percent
        .map_or_else(|| "Battery".into(), |p| format!("{p}%"))
}

/// The second line: charging or on the battery, and the time left when the system knows it.
pub fn detail(status: &Status) -> String {
    let full = status.percent == Some(100);
    if status.charging {
        return if full { "Fully charged" } else { "Charging" }.into();
    }
    if status.ac_online == Some(true) {
        return if full {
            "Fully charged · Plugged in"
        } else {
            "Plugged in · Not charging"
        }
        .into();
    }
    match status.seconds_left {
        Some(s) => format!("On battery · {} left", duration(s)),
        None => "On battery".into(),
    }
}

/// "3 h 12 min", "1 h", "45 min", "Less than a minute": `seconds` rounded to the minute.
pub fn duration(seconds: u32) -> String {
    let minutes = (u64::from(seconds) + 30) / 60;
    let (h, m) = (minutes / 60, minutes % 60);
    match (h, m) {
        (0, 0) => "less than a minute".into(),
        (0, m) => format!("{m} min"),
        (h, 0) => format!("{h} h"),
        (h, m) => format!("{h} h {m} min"),
    }
}

/// What the popover calls a power mode (the names of the Settings app's "Power mode" list).
pub fn mode_label(mode: Mode) -> &'static str {
    match mode {
        Mode::BatterySaver => "Energy saver",
        Mode::BetterBattery => "Best power efficiency",
        Mode::Balanced => "Balanced",
        Mode::HighPerformance => "Best performance",
        Mode::MaxPerformance => "Maximum performance",
        Mode::GameMode => "Game mode",
        Mode::MixedReality => "Mixed reality",
    }
}

/// The energy saver's value in the popover.
pub fn saver_label(on: bool) -> &'static str {
    if on {
        "On"
    } else {
        "Off"
    }
}

/// Whether the bar shows the battery item (`top_bar.battery`); set by the app, read by an open popover (it closes when the
/// item goes off).
static ITEM_ON: AtomicBool = AtomicBool::new(false);

pub fn set_item_on(on: bool) {
    ITEM_ON.store(on, Ordering::Relaxed);
}

pub fn item_on() -> bool {
    ITEM_ON.load(Ordering::Relaxed)
}

/// Whether the power notifications (level, source, effective power mode) should run: the item is on and the machine has a
/// battery. A desktop registers nothing; `PBT_APMPOWERSTATUSCHANGE` (no registration needed) re-asks when a battery
/// appears or goes away.
pub fn listens(item_on: bool, status: &Status) -> bool {
    item_on && status.present
}

/// Starts following the power mode; a change posts `WM_APP_BATTERY` to the app window. Harmless when it runs already.
pub fn start() {
    if let Err(e) = dbb_win::power::start(crate::msgs::post_battery) {
        log::warn!("battery: {e}; the power mode is not shown");
    }
}

/// Stops following the power mode (the setting went off, or the UI leaves).
pub fn stop() {
    dbb_win::power::stop();
}

#[cfg(test)]
mod tests;

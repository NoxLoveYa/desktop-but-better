//! The volume status item's logic that is not drawing (`docs/visual-design.md` 4): which speaker glyph a level gets, the
//! mouse wheel's accumulation and step, and the service that tells the app when the volume changed.
//!
//! The Core Audio work is `dbb_win::audio` (a worker thread that blocks until the system reports a change). Here
//! [`start`] hands it the function that posts [`crate::msgs::WM_APP_AUDIO`] to the app window; nothing runs in between.
//!
//! # The wheel's limits
//!
//! The bar's input window forwards `WM_MOUSEWHEEL` with the delta in `lParam` (`glass_window/native.rs`); the pointer's
//! item is the one the last mouse move found. The system delivers the wheel to the window under the pointer only while
//! "Scroll inactive windows when I hover over them" is on (the default); with it off the wheel goes to the focused
//! window and the item never sees it. Horizontal wheels (`WM_MOUSEHWHEEL`) are not used. A notch is 120 units and
//! moves the volume 2 %; a precision wheel's smaller steps add up ([`Wheel`]) and are forgotten when the pointer
//! leaves the item. Over the open popover the wheel moves its slider the same way.

use dbb_win::glyph::Glyph;

/// One notch of a wheel (`WHEEL_DELTA`).
pub const WHEEL_NOTCH: i32 = 120;
/// What one notch changes: two percent of the volume.
pub const WHEEL_STEP_PERCENT: i32 = 2;

/// The speaker glyph of a level: crossed when muted, no waves at 0 %, then one wave up to a third, two up to two thirds
/// and three above.
pub fn glyph_for(percent: u32, muted: bool) -> Glyph {
    match (muted, percent) {
        (true, _) => Glyph::SpeakerMuted,
        (false, 0) => Glyph::Speaker0,
        (false, 1..=33) => Glyph::Speaker1,
        (false, 34..=66) => Glyph::Speaker2,
        _ => Glyph::Speaker3,
    }
}

/// Adds up the wheel deltas of one item: a notch is 120, a high-precision wheel sends smaller steps that count when they
/// add up to one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Wheel {
    rest: i32,
}

impl Wheel {
    /// Takes one wheel message's delta (positive: away from the user = louder) and returns the whole notches it
    /// completed, with the sign of the movement. A turn the other way drops what was left over.
    pub fn push(&mut self, delta: i32) -> i32 {
        if delta == 0 {
            return 0;
        }
        if self.rest != 0 && (self.rest > 0) != (delta > 0) {
            self.rest = 0;
        }
        self.rest = self.rest.saturating_add(delta);
        let notches = self.rest / WHEEL_NOTCH;
        self.rest -= notches * WHEEL_NOTCH;
        notches
    }

    /// Forgets the part of a notch that was added up (the pointer left the item).
    pub fn reset(&mut self) {
        self.rest = 0;
    }
}

/// `percent` moved by `notches` steps of [`WHEEL_STEP_PERCENT`], within 0 to 100.
pub fn stepped(percent: u32, notches: i32) -> u32 {
    (i64::from(percent) + i64::from(notches) * i64::from(WHEEL_STEP_PERCENT)).clamp(0, 100) as u32
}

/// Starts the audio service; its changes post `WM_APP_AUDIO` to the app window. Harmless when it runs already.
pub fn start() {
    if let Err(e) = dbb_win::audio::start(crate::msgs::post_audio) {
        log::warn!("volume: {e}");
    }
}

/// Stops the audio service (the setting went off, or the UI leaves).
pub fn stop() {
    dbb_win::audio::stop();
}

#[cfg(test)]
mod tests;

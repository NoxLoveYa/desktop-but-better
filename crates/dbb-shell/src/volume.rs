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
mod tests {
    use super::*;

    #[test]
    fn the_glyph_follows_the_level_in_thirds() {
        assert_eq!(glyph_for(0, false), Glyph::Speaker0);
        assert_eq!(
            (glyph_for(1, false), glyph_for(33, false)),
            (Glyph::Speaker1, Glyph::Speaker1)
        );
        assert_eq!(
            (glyph_for(34, false), glyph_for(66, false)),
            (Glyph::Speaker2, Glyph::Speaker2)
        );
        assert_eq!(
            (glyph_for(67, false), glyph_for(100, false)),
            (Glyph::Speaker3, Glyph::Speaker3)
        );
    }

    #[test]
    fn muted_wins_at_every_level() {
        for p in [0, 1, 50, 100] {
            assert_eq!(glyph_for(p, true), Glyph::SpeakerMuted, "{p}");
        }
    }

    #[test]
    fn a_notch_is_one_step_and_a_precision_wheel_adds_up() {
        let mut w = Wheel::default();
        assert_eq!(w.push(120), 1);
        assert_eq!(w.push(-120), -1);
        assert_eq!(w.push(240), 2, "a fast wheel sends several notches at once");
        // A precision wheel: 30 four times make one notch.
        assert_eq!(
            [w.push(30), w.push(30), w.push(30), w.push(30)],
            [0, 0, 0, 1]
        );
        assert_eq!(w.push(0), 0);
    }

    #[test]
    fn a_turn_the_other_way_forgets_the_leftover() {
        let mut w = Wheel::default();
        assert_eq!(w.push(90), 0);
        // 90 forward then 60 back is not "30 forward": it starts again from the new direction.
        assert_eq!(w.push(-60), 0);
        assert_eq!(w.push(-60), -1);
        let mut w = Wheel::default();
        w.push(100);
        w.reset();
        assert_eq!(w.push(100), 0, "the 100 before the reset is gone");
        assert_eq!(w.push(20), 1);
    }

    #[test]
    fn a_leftover_over_a_notch_keeps_the_remainder() {
        let mut w = Wheel::default();
        assert_eq!(w.push(150), 1);
        assert_eq!(w.push(90), 1, "30 left over plus 90 completes the second");
        assert_eq!(
            w.push(-i32::MAX),
            -17_895_697,
            "no overflow on a silly delta"
        );
    }

    #[test]
    fn a_step_is_two_percent_and_stays_in_range() {
        assert_eq!(
            (stepped(50, 1), stepped(50, -1), stepped(50, 3)),
            (52, 48, 56)
        );
        assert_eq!(
            (
                stepped(99, 1),
                stepped(1, -1),
                stepped(0, -5),
                stepped(100, 5)
            ),
            (100, 0, 0, 100)
        );
        assert_eq!(stepped(40, 0), 40);
    }
}

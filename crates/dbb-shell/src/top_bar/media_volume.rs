//! The media item's volume slider as numbers (docs/media-player.md 5.2a). Pure.
//!
//! The slider sets the volume of the app behind the shown session, in whole percent. The knob's centre is on the track's
//! left edge at 0 % and on its right edge at 100 %; the pointer's x maps linearly, and everything beyond either end is that
//! end.

use crate::bar::Rect;
use crate::media::volume::{Level, Scope};

/// What one wheel notch changes, in percent.
pub const WHEEL_STEP: i32 = 5;

/// What the bar draws of the app's volume: whole percent and whether it is muted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Draw {
    pub percent: u32,
    pub muted: bool,
}

/// The level the slider shows; `None`: no slider. Only the app's own session has one: the output device's level
/// (`Scope::System`, the fallback of the popover) is the speaker item's, not this slider's.
pub fn draw_of(level: Option<Level>) -> Option<Draw> {
    level.filter(|l| l.scope == Scope::App).map(|l| Draw {
        percent: percent_of(l.volume),
        muted: l.muted,
    })
}

/// A level (0.0 to 1.0) in whole percent.
pub fn percent_of(volume: f32) -> u32 {
    (volume.clamp(0.0, 1.0) * 100.0).round() as u32
}

/// The volume (0.0 to 1.0, whole percent) for a pointer at window x `x` on `track`.
pub fn volume_at(x: i32, track: Rect) -> f32 {
    let width = track.width();
    if width <= 0 {
        return 0.0;
    }
    let fraction = (f64::from(x - track.left) / f64::from(width)).clamp(0.0, 1.0);
    (fraction * 100.0).round() as f32 / 100.0
}

/// Where the knob's centre is (window x) for `percent` on `track`.
pub fn knob_x(track: Rect, percent: u32) -> f32 {
    track.left as f32 + track.width() as f32 * percent.min(100) as f32 / 100.0
}

/// `percent` moved by `notches` wheel notches of [`WHEEL_STEP`], within 0 to 100.
pub fn stepped(percent: u32, notches: i32) -> u32 {
    (i64::from(percent) + i64::from(notches) * i64::from(WHEEL_STEP)).clamp(0, 100) as u32
}

#[cfg(test)]
mod tests;

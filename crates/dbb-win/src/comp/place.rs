//! Where a glass sprite and its rounded clip go for a glass rectangle: pure geometry, so the two
//! modes of `GlassSprite::set_rect` are unit-tested without a compositor.
//!
//! * [`RectMode::Resize`]: the sprite takes the rectangle's offset and size and the clip sits at
//!   its origin. Simple; the host backdrop's content swims by up to about 1.7 px while the
//!   sprite's offset changes (S1a-2).
//! * [`RectMode::ClipOnly`]: the sprite stays at its `bounds` (the largest rectangle the glass
//!   will ever have) and only the clip moves and grows, relative to the sprite. The blurred
//!   backdrop stays still (0 frames over 0.5 px in S1a-2) and an update is two property sets
//!   instead of five. Preferred for a dock that magnifies.
//!
//! Coordinates are window pixels, floats: the edges anti-alias, as the overlay's do.

use dbb_glass::RectF;

/// How `set_rect` moves the sprite.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RectMode {
    /// Sprite and clip follow the rectangle.
    #[default]
    Resize,
    /// The sprite stays at its bounds; only the clip follows the rectangle.
    ClipOnly,
}

/// Sprite and clip properties for one rectangle. The clip is local to the sprite.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    /// Sprite offset in the window.
    pub sprite_offset: [f32; 2],
    /// Sprite size.
    pub sprite_size: [f32; 2],
    /// Clip offset in the sprite.
    pub clip_offset: [f32; 2],
    /// Clip size.
    pub clip_size: [f32; 2],
    /// Corner radius of the clip, at most half the shorter side.
    pub radius: f32,
}

/// Replaces NaN and infinities with 0 and negative sizes with 0.
fn rect(r: RectF) -> RectF {
    let f = |v: f32| if v.is_finite() { v } else { 0.0 };
    RectF {
        x: f(r.x),
        y: f(r.y),
        w: f(r.w).max(0.0),
        h: f(r.h).max(0.0),
    }
}

/// A corner radius for a `w` x `h` clip: at least 0 (NaN counts as 0), at most half the shorter
/// side (the composition geometry would round it down itself, but the cap keeps the cached value
/// honest).
pub fn clamp_radius(radius: f32, w: f32, h: f32) -> f32 {
    if radius.is_nan() {
        return 0.0;
    }
    radius.clamp(0.0, 0.5 * w.min(h).max(0.0))
}

/// The placement of `target` in `mode`. `bounds` is only read in [`RectMode::ClipOnly`].
pub fn place(mode: RectMode, bounds: RectF, target: RectF, radius: f32) -> Placement {
    let target = rect(target);
    let radius = clamp_radius(radius, target.w, target.h);
    match mode {
        RectMode::Resize => Placement {
            sprite_offset: [target.x, target.y],
            sprite_size: [target.w, target.h],
            clip_offset: [0.0, 0.0],
            clip_size: [target.w, target.h],
            radius,
        },
        RectMode::ClipOnly => {
            let b = rect(bounds);
            Placement {
                sprite_offset: [b.x, b.y],
                sprite_size: [b.w, b.h],
                clip_offset: [target.x - b.x, target.y - b.y],
                clip_size: [target.w, target.h],
                radius,
            }
        }
    }
}

#[cfg(test)]
mod tests;

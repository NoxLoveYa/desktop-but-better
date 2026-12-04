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
mod tests {
    use super::*;

    const fn r(x: f32, y: f32, w: f32, h: f32) -> RectF {
        RectF { x, y, w, h }
    }

    #[test]
    fn resize_moves_the_sprite_and_clips_at_its_origin() {
        let p = place(
            RectMode::Resize,
            r(0.0, 0.0, 700.0, 100.0),
            r(20.5, 10.0, 460.0, 79.0),
            28.0,
        );
        assert_eq!(p.sprite_offset, [20.5, 10.0]);
        assert_eq!(p.sprite_size, [460.0, 79.0]);
        assert_eq!(p.clip_offset, [0.0, 0.0]);
        assert_eq!(p.clip_size, [460.0, 79.0]);
        assert_eq!(p.radius, 28.0);
    }

    #[test]
    fn clip_only_keeps_the_sprite_and_offsets_the_clip_relative_to_it() {
        let bounds = r(10.0, 5.0, 700.0, 100.0);
        let a = place(
            RectMode::ClipOnly,
            bounds,
            r(130.0, 10.0, 460.0, 79.0),
            20.0,
        );
        let b = place(RectMode::ClipOnly, bounds, r(60.0, 10.0, 600.0, 79.0), 20.0);
        for p in [a, b] {
            assert_eq!(p.sprite_offset, [10.0, 5.0]);
            assert_eq!(p.sprite_size, [700.0, 100.0]);
        }
        assert_eq!(a.clip_offset, [120.0, 5.0]);
        assert_eq!(a.clip_size, [460.0, 79.0]);
        assert_eq!(b.clip_offset, [50.0, 5.0]);
        assert_eq!(b.clip_size, [600.0, 79.0]);
    }

    #[test]
    fn radius_is_at_most_half_the_shorter_side_and_never_negative() {
        assert_eq!(clamp_radius(50.0, 460.0, 79.0), 39.5);
        assert_eq!(clamp_radius(-3.0, 460.0, 79.0), 0.0);
        assert_eq!(clamp_radius(f32::NAN, 460.0, 79.0), 0.0);
        assert_eq!(clamp_radius(10.0, 0.0, 79.0), 0.0);
        let p = place(
            RectMode::Resize,
            r(0.0, 0.0, 10.0, 10.0),
            r(0.0, 0.0, 40.0, 20.0),
            99.0,
        );
        assert_eq!(p.radius, 10.0);
    }

    #[test]
    fn broken_rects_become_empty_not_nan() {
        let p = place(
            RectMode::Resize,
            r(0.0, 0.0, 1.0, 1.0),
            r(f32::NAN, 3.0, -5.0, f32::INFINITY),
            4.0,
        );
        assert_eq!(p.sprite_offset, [0.0, 3.0]);
        assert_eq!(p.sprite_size, [0.0, 0.0]);
        assert_eq!(p.radius, 0.0);
        let p = place(
            RectMode::ClipOnly,
            r(f32::NAN, 0.0, 9.0, 9.0),
            r(1.0, 1.0, 2.0, 2.0),
            0.0,
        );
        assert_eq!(p.sprite_offset, [0.0, 0.0]);
        assert_eq!(p.clip_offset, [1.0, 1.0]);
    }
}

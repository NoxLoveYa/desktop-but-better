//! Quad description, packing and canvas bounds, and the destination [`View`].

use crate::geom::Rect;

/// Bytes of the `View` uniform.
pub const VIEW_UNIFORM_SIZE: u64 = 16;
/// Bytes of the `Quad` uniform.
pub const QUAD_UNIFORM_SIZE: u64 = 80;

/// What a destination texture holds: its top-left pixel sits at canvas pixel `origin`.
/// The Composite target is the canvas (`origin` 0); the Layer target sits at its window
/// position, and the work texture is canvas-sized.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct View {
    /// Canvas pixel of the destination's top-left texel.
    pub origin: [i32; 2],
    /// Size of the destination texture in px.
    pub size: [u32; 2],
}

impl View {
    /// Uniform layout (16 bytes): `[origin.x, origin.y, size.w, size.h]` as f32.
    pub fn pack(&self) -> [f32; 4] {
        [
            self.origin[0] as f32,
            self.origin[1] as f32,
            self.size[0] as f32,
            self.size[1] as f32,
        ]
    }

    /// Canvas-pixel `bounds` clipped to this destination, as a scissor rect in destination
    /// pixels (`x, y, w, h`). `None` when nothing is left, so the caller skips the draw.
    pub fn scissor(&self, bounds: Rect) -> Option<[u32; 4]> {
        let x0 = i64::from(bounds.x).max(i64::from(self.origin[0]));
        let y0 = i64::from(bounds.y).max(i64::from(self.origin[1]));
        let x1 = (i64::from(bounds.x) + i64::from(bounds.w))
            .min(i64::from(self.origin[0]) + i64::from(self.size[0]));
        let y1 = (i64::from(bounds.y) + i64::from(bounds.h))
            .min(i64::from(self.origin[1]) + i64::from(self.size[1]));
        if x1 <= x0 || y1 <= y0 {
            return None;
        }
        Some([
            (x0 - i64::from(self.origin[0])) as u32,
            (y0 - i64::from(self.origin[1])) as u32,
            (x1 - x0) as u32,
            (y1 - y0) as u32,
        ])
    }
}

/// Integer canvas bounds of a float rect `[x, y, w, h]`, the one rule for every quad and
/// content item (`RectF` rects go through it too): `floor(x)..ceil(x + w)` by
/// `floor(y)..ceil(y + h)`. The shader's coverage is `saturate(0.5 - d)`, so no pixel outside
/// this box is touched.
///
/// A rect without area is empty (`w == h == 0`, at the floored origin): a zero or negative
/// width or height. So is a rect with a NaN or infinite value (at the origin). Such a quad
/// draws nothing (`QuadParams::pack` zeroes the size of a non-finite rect, the shader
/// returns early on a zero size) and causes no dependency, wherever it sits: a zero-width
/// rect at a fractional x would otherwise cover half of one pixel column.
pub fn quad_bounds(rect: [f32; 4]) -> Rect {
    let [x, y, w, h] = rect;
    if !rect.iter().all(|v| v.is_finite()) {
        return Rect {
            x: 0,
            y: 0,
            w: 0,
            h: 0,
        };
    }
    // Float to int casts saturate, so absurd rects stay finite.
    let origin = Rect {
        x: x.floor() as i32,
        y: y.floor() as i32,
        w: 0,
        h: 0,
    };
    if !(w > 0.0 && h > 0.0) {
        return origin;
    }
    let extent = |end: f32, start: i32| {
        (i64::from(end.ceil() as i32) - i64::from(start)).clamp(0, i64::from(u32::MAX)) as u32
    };
    Rect {
        w: extent(x + w, origin.x),
        h: extent(y + h, origin.y),
        ..origin
    }
}

/// Colours are straight alpha, gamma space, 0..1; packed premultiplied.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Fill {
    /// One straight-alpha RGBA colour.
    Solid([f32; 4]),
    /// Linear gradient; `start` and `end` are in item-local pixels (relative to the rect's
    /// top-left). A zero-length axis gives `from`.
    Linear {
        /// Straight-alpha RGBA colour at `start`.
        from: [f32; 4],
        /// Straight-alpha RGBA colour at `end`.
        to: [f32; 4],
        /// Gradient start, item-local px.
        start: [f32; 2],
        /// Gradient end, item-local px.
        end: [f32; 2],
    },
}

/// Everything the shader needs for one quad except the image (see [`QuadBinding`](super::QuadBinding)).
/// Pixel = image texel (white without an image) * fill * coverage * opacity.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct QuadParams {
    /// Canvas pixels: x, y, width, height. Edges are anti-aliased.
    pub rect: [f32; 4],
    /// Also clips the image. Clamped to half the shorter side by the shader.
    pub corner_radius_px: f32,
    /// `Solid(white)` for an untinted image.
    pub fill: Fill,
    /// Multiplies the whole quad, 0..1.
    pub opacity: f32,
}

fn premultiplied(colour: [f32; 4]) -> [f32; 4] {
    let a = colour[3].clamp(0.0, 1.0);
    [
        colour[0].clamp(0.0, 1.0) * a,
        colour[1].clamp(0.0, 1.0) * a,
        colour[2].clamp(0.0, 1.0) * a,
        a,
    ]
}

impl QuadParams {
    /// Uniform layout (80 bytes, five vec4):
    ///
    /// | vec4 | contents |
    /// | --- | --- |
    /// | 0 `rect` | x, y, w, h (canvas px) |
    /// | 1 `shape` | corner radius (px), opacity (0..1), has_image (0 or 1), unused |
    /// | 2 `colour_a` | premultiplied start colour |
    /// | 3 `colour_b` | premultiplied end colour (equals `colour_a` for `Solid`) |
    /// | 4 `gradient` | start xy, end xy (item-local px); zero for `Solid` |
    pub fn pack(&self, has_image: bool) -> [f32; 20] {
        let (a, b, axis) = match self.fill {
            Fill::Solid(c) => (premultiplied(c), premultiplied(c), [0.0; 4]),
            Fill::Linear {
                from,
                to,
                start,
                end,
            } => (
                premultiplied(from),
                premultiplied(to),
                [start[0], start[1], end[0], end[1]],
            ),
        };
        let mut data = [0.0f32; 20];
        // A rect with a NaN or infinite value draws nothing (zero size, like its bounds).
        let rect = if self.rect.iter().all(|v| v.is_finite()) {
            self.rect
        } else {
            [0.0; 4]
        };
        data[0..4].copy_from_slice(&rect);
        data[4] = self.corner_radius_px.max(0.0);
        data[5] = self.opacity.clamp(0.0, 1.0);
        data[6] = if has_image { 1.0 } else { 0.0 };
        data[8..12].copy_from_slice(&a);
        data[12..16].copy_from_slice(&b);
        data[16..20].copy_from_slice(&axis);
        data
    }

    /// The canvas pixels the quad can touch, see [`quad_bounds`].
    pub fn bounds(&self) -> Rect {
        quad_bounds(self.rect)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scissor_clips_to_destination() {
        let view = View {
            origin: [100, 50],
            size: [64, 32],
        };
        let b = |x, y, w, h| Rect { x, y, w, h };
        assert_eq!(view.scissor(b(100, 50, 64, 32)), Some([0, 0, 64, 32]));
        assert_eq!(view.scissor(b(90, 40, 20, 20)), Some([0, 0, 10, 10]));
        assert_eq!(view.scissor(b(150, 70, 100, 100)), Some([50, 20, 14, 12]));
        assert_eq!(view.scissor(b(164, 50, 10, 10)), None);
        assert_eq!(view.scissor(b(0, 0, 100, 100)), None);
        assert_eq!(view.scissor(b(110, 60, 0, 5)), None);
    }

    #[test]
    fn quad_bounds_floor_and_ceil() {
        assert_eq!(
            quad_bounds([10.5, 3.0, 4.0, 2.25]),
            Rect {
                x: 10,
                y: 3,
                w: 5,
                h: 3
            }
        );
        assert_eq!(
            quad_bounds([-2.5, -0.5, 1.0, 1.0]),
            Rect {
                x: -3,
                y: -1,
                w: 2,
                h: 2
            }
        );
        // Same results for the RectF of the scene (10.25 + 20.5 = 30.75 -> 31).
        assert_eq!(
            quad_bounds([10.25, 5.0, 20.5, 3.0]),
            Rect {
                x: 10,
                y: 5,
                w: 21,
                h: 3
            }
        );
    }

    #[test]
    fn quad_bounds_without_area_are_empty() {
        let empty = |rect: [f32; 4]| {
            let r = quad_bounds(rect);
            (r.w, r.h)
        };
        // Zero width or height, also at a fractional position (the old rule gave a column).
        assert_eq!(empty([10.5, 3.0, 0.0, 5.0]), (0, 0));
        assert_eq!(empty([10.0, 3.5, 5.0, 0.0]), (0, 0));
        // Negative size.
        assert_eq!(empty([10.0, 3.0, -4.0, 5.0]), (0, 0));
        assert_eq!(empty([-2.5, -0.5, 1.0, -4.0]), (0, 0));
        // NaN or infinity anywhere is empty, never a huge draw.
        for rect in [
            [f32::NAN, 0.0, 1.0, 1.0],
            [0.0, f32::NAN, 1.0, 1.0],
            [0.0, 0.0, f32::NAN, 1.0],
            [0.0, 0.0, 1.0, f32::NAN],
            [0.0, 0.0, f32::INFINITY, 1.0],
            [f32::NEG_INFINITY, 0.0, 1.0, 1.0],
        ] {
            assert_eq!(empty(rect), (0, 0), "{rect:?}");
            // And it packs to a zero size, so the shader draws nothing either.
            let q = QuadParams {
                rect,
                corner_radius_px: 0.0,
                fill: Fill::Solid([1.0; 4]),
                opacity: 1.0,
            };
            assert_eq!(q.pack(false)[0..4], [0.0; 4], "{rect:?}");
        }
        // A rect with area is not.
        assert_eq!(empty([10.5, 3.0, 0.01, 5.0]), (1, 5));
    }

    #[test]
    fn quad_pack_layout() {
        let q = QuadParams {
            rect: [1.0, 2.0, 3.0, 4.0],
            corner_radius_px: 5.0,
            fill: Fill::Linear {
                from: [1.0, 0.5, 0.0, 0.5],
                to: [0.0, 0.0, 1.0, 1.0],
                start: [6.0, 7.0],
                end: [8.0, 9.0],
            },
            opacity: 2.0,
        };
        let p = q.pack(true);
        assert_eq!(&p[0..4], &[1.0, 2.0, 3.0, 4.0]);
        assert_eq!(&p[4..8], &[5.0, 1.0, 1.0, 0.0]);
        assert_eq!(&p[8..12], &[0.5, 0.25, 0.0, 0.5]);
        assert_eq!(&p[12..16], &[0.0, 0.0, 1.0, 1.0]);
        assert_eq!(&p[16..20], &[6.0, 7.0, 8.0, 9.0]);
        let s = QuadParams {
            fill: Fill::Solid([0.2, 0.4, 0.6, 1.0]),
            ..q
        }
        .pack(false);
        assert_eq!(&s[8..12], &s[12..16]);
        assert_eq!(&s[16..20], &[0.0; 4]);
        assert_eq!(s[6], 0.0);
    }
}

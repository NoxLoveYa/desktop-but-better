//! Pixel rectangles and the integer rect algebra of the glass library.
//!
//! [`Rect`] is an integer pixel rectangle; [`RectF`] is the float placement of a content item.
//! The free functions are pure: the planner, the scene and the blur chain share them, so there
//! is one rule for overlap, bounding box, growth and clamping. Coordinates are canvas pixels,
//! x right and y down; a rect covers `x..x + w` and `y..y + h`, so rects that only touch
//! do not overlap.

use crate::content::quad_bounds;

/// Integer pixel rectangle: top-left corner and size. A rect with `w == 0` or `h == 0` is empty.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    /// Left edge, canvas pixels (may be negative).
    pub x: i32,
    /// Top edge, canvas pixels (may be negative).
    pub y: i32,
    /// Width in pixels.
    pub w: u32,
    /// Height in pixels.
    pub h: u32,
}

/// Float pixel rectangle, the placement of a content item. Its edges are anti-aliased by the
/// shader.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct RectF {
    /// Left edge, canvas pixels.
    pub x: f32,
    /// Top edge, canvas pixels.
    pub y: f32,
    /// Width in pixels.
    pub w: f32,
    /// Height in pixels.
    pub h: f32,
}

impl RectF {
    /// Smallest integer rect that holds every pixel the rect can touch; a rect without area
    /// (zero or negative size, NaN) is empty. This is `content::quad_bounds`, the one rule for
    /// planning, scissors and the shader's early exit.
    pub fn pixel_bounds(&self) -> Rect {
        quad_bounds([self.x, self.y, self.w, self.h])
    }
}

fn right(r: Rect) -> i64 {
    i64::from(r.x) + i64::from(r.w)
}

fn bottom(r: Rect) -> i64 {
    i64::from(r.y) + i64::from(r.h)
}

/// True when the rect has no area.
pub fn is_empty(r: Rect) -> bool {
    r.w == 0 || r.h == 0
}

/// Overlap of two rects, `None` when it has no area (touching edges do not count).
///
/// ```
/// use dbb_glass::geom::{intersect, Rect};
///
/// let a = Rect { x: 0, y: 0, w: 10, h: 10 };
/// let b = Rect { x: 5, y: 5, w: 10, h: 10 };
/// assert_eq!(intersect(a, b), Some(Rect { x: 5, y: 5, w: 5, h: 5 }));
/// // Touching edges are not an overlap.
/// assert_eq!(intersect(a, Rect { x: 10, y: 0, w: 5, h: 5 }), None);
/// ```
pub fn intersect(a: Rect, b: Rect) -> Option<Rect> {
    let x0 = i64::from(a.x).max(i64::from(b.x));
    let y0 = i64::from(a.y).max(i64::from(b.y));
    let x1 = right(a).min(right(b));
    let y1 = bottom(a).min(bottom(b));
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    Some(Rect {
        x: x0 as i32,
        y: y0 as i32,
        w: (x1 - x0) as u32,
        h: (y1 - y0) as u32,
    })
}

/// True when the rects overlap with a non-zero area.
pub fn intersects(a: Rect, b: Rect) -> bool {
    intersect(a, b).is_some()
}

/// Bounding rect of both. An empty rect does not contribute.
pub fn union(a: Rect, b: Rect) -> Rect {
    if is_empty(a) {
        return b;
    }
    if is_empty(b) {
        return a;
    }
    let x0 = i64::from(a.x).min(i64::from(b.x));
    let y0 = i64::from(a.y).min(i64::from(b.y));
    let x1 = right(a).max(right(b));
    let y1 = bottom(a).max(bottom(b));
    Rect {
        x: x0 as i32,
        y: y0 as i32,
        w: (x1 - x0) as u32,
        h: (y1 - y0) as u32,
    }
}

/// `r` grown by `by` pixels on every side.
pub fn grow(r: Rect, by: u32) -> Rect {
    Rect {
        x: r.x.saturating_sub(by as i32),
        y: r.y.saturating_sub(by as i32),
        w: r.w.saturating_add(by.saturating_mul(2)),
        h: r.h.saturating_add(by.saturating_mul(2)),
    }
}

/// `r` clipped to the canvas `(0, 0, canvas)`. A rect fully outside gives an empty rect at the
/// origin.
pub fn clamp(r: Rect, canvas: [u32; 2]) -> Rect {
    let whole = Rect {
        x: 0,
        y: 0,
        w: canvas[0],
        h: canvas[1],
    };
    intersect(r, whole).unwrap_or(Rect {
        x: 0,
        y: 0,
        w: 0,
        h: 0,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: i32, y: i32, w: u32, h: u32) -> Rect {
        Rect { x, y, w, h }
    }

    #[test]
    fn rect_helpers() {
        let a = rect(0, 0, 10, 10);
        assert_eq!(intersect(a, rect(5, 5, 10, 10)), Some(rect(5, 5, 5, 5)));
        assert_eq!(intersect(a, rect(10, 0, 5, 5)), None);
        assert_eq!(intersect(a, rect(0, 0, 0, 5)), None);
        assert_eq!(union(a, rect(20, -5, 5, 5)), rect(0, -5, 25, 15));
        assert_eq!(union(a, rect(50, 50, 0, 0)), a);
        assert_eq!(union(rect(7, 7, 0, 3), a), a);
        assert_eq!(grow(a, 3), rect(-3, -3, 16, 16));
        assert_eq!(clamp(rect(-5, -5, 20, 20), [12, 8]), rect(0, 0, 12, 8));
        assert_eq!(clamp(rect(100, 100, 5, 5), [12, 8]), rect(0, 0, 0, 0));
        // Large values do not overflow.
        let big = rect(i32::MAX - 1, 0, u32::MAX, 4);
        assert!(!intersects(big, a));
    }

    #[test]
    fn pixel_bounds_of_float_rects() {
        let r = RectF {
            x: 10.25,
            y: 5.0,
            w: 20.5,
            h: 3.0,
        };
        assert_eq!(r.pixel_bounds(), rect(10, 5, 21, 3));
        // One rule with `quad_bounds`: no area is empty, at a fractional position too.
        for (x, w, h) in [(10.5, 0.0, 4.0), (-2.5, 1.0, -4.0), (3.0, -1.0, 2.0)] {
            let none = RectF { x, y: -0.5, w, h };
            assert!(is_empty(none.pixel_bounds()), "{none:?}");
        }
        let nan = RectF {
            x: f32::NAN,
            y: 0.0,
            w: 1.0,
            h: 1.0,
        };
        assert!(is_empty(nan.pixel_bounds()));
    }
}

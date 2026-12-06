//! Vector primitives as signed distance functions. A distance is negative inside a shape,
//! positive outside, and in the same units as the point, so the caller can turn it into
//! antialiased coverage at any size.

use std::f32::consts::PI;

/// A point or a size in grid units.
pub type Vec2 = [f32; 2];

/// One filled primitive. Strokes are shapes too: a [`Shape::Line`] is a stroke with round caps
/// and an [`Shape::Arc`] a curved one.
#[derive(Clone, Debug, PartialEq)]
pub enum Shape {
    /// A filled circle.
    Circle { center: Vec2, radius: f32 },
    /// A filled rounded rectangle; `radius` is clamped to the smaller half size.
    RoundRect {
        center: Vec2,
        half: Vec2,
        radius: f32,
    },
    /// A stroke from `a` to `b`, `half_width` each side of the segment, with round caps.
    Line { a: Vec2, b: Vec2, half_width: f32 },
    /// A circular stroke around `center`. It starts at `start_deg` and runs `sweep_deg`
    /// clockwise on screen (angles grow clockwise because y points down; 0 is right, 90 is
    /// down). A sweep of 360 or more is a full ring; a partial arc has round caps.
    Arc {
        center: Vec2,
        radius: f32,
        half_width: f32,
        start_deg: f32,
        sweep_deg: f32,
    },
    /// A filled polygon with straight edges, at least three points, any winding.
    Polygon(Vec<Vec2>),
}

/// How a shape combines with what is already drawn.
#[derive(Clone, Debug, PartialEq)]
pub enum Op {
    /// Adds the shape (union).
    Add(Shape),
    /// Cuts the shape out of what is drawn so far.
    Sub(Shape),
}

impl Shape {
    /// Signed distance from `p` to the outline: negative inside, positive outside.
    pub fn distance(&self, p: Vec2) -> f32 {
        match self {
            Self::Circle { center, radius } => length(sub(p, *center)) - radius,
            Self::RoundRect {
                center,
                half,
                radius,
            } => {
                let r = radius.clamp(0.0, half[0].min(half[1]));
                let q = [
                    (p[0] - center[0]).abs() - (half[0] - r),
                    (p[1] - center[1]).abs() - (half[1] - r),
                ];
                length([q[0].max(0.0), q[1].max(0.0)]) + q[0].max(q[1]).min(0.0) - r
            }
            Self::Line { a, b, half_width } => segment_distance(p, *a, *b) - half_width,
            Self::Arc {
                center,
                radius,
                half_width,
                start_deg,
                sweep_deg,
            } => {
                let rel = sub(p, *center);
                let ring = (length(rel) - radius).abs() - half_width;
                if *sweep_deg >= 360.0 {
                    return ring;
                }
                let angle = rel[1].atan2(rel[0]).to_degrees();
                if (angle - start_deg).rem_euclid(360.0) <= *sweep_deg {
                    return ring;
                }
                let end = |deg: f32| {
                    let rad = deg * PI / 180.0;
                    [
                        center[0] + radius * rad.cos(),
                        center[1] + radius * rad.sin(),
                    ]
                };
                let cap = |deg: f32| length(sub(p, end(deg))) - half_width;
                cap(*start_deg).min(cap(start_deg + sweep_deg))
            }
            Self::Polygon(points) => polygon_distance(p, points),
        }
    }
}

fn sub(a: Vec2, b: Vec2) -> Vec2 {
    [a[0] - b[0], a[1] - b[1]]
}

fn length(v: Vec2) -> f32 {
    v[0].hypot(v[1])
}

fn dot(a: Vec2, b: Vec2) -> f32 {
    a[0] * b[0] + a[1] * b[1]
}

/// Distance from `p` to the segment `a`-`b`.
fn segment_distance(p: Vec2, a: Vec2, b: Vec2) -> f32 {
    let pa = sub(p, a);
    let ba = sub(b, a);
    let len2 = dot(ba, ba);
    let t = if len2 > 0.0 {
        (dot(pa, ba) / len2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    length([pa[0] - ba[0] * t, pa[1] - ba[1] * t])
}

/// Signed distance to a polygon: the distance to the nearest edge, negative inside (even-odd).
fn polygon_distance(p: Vec2, points: &[Vec2]) -> f32 {
    let mut distance = f32::MAX;
    let mut inside = false;
    let mut j = points.len().saturating_sub(1);
    for (i, &a) in points.iter().enumerate() {
        let b = points[j];
        distance = distance.min(segment_distance(p, a, b));
        if (a[1] > p[1]) != (b[1] > p[1])
            && p[0] < (b[0] - a[0]) * (p[1] - a[1]) / (b[1] - a[1]) + a[0]
        {
            inside = !inside;
        }
        j = i;
    }
    if inside {
        -distance
    } else {
        distance
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-4
    }

    #[test]
    fn circle_and_round_rect_distances() {
        let c = Shape::Circle {
            center: [5.0, 5.0],
            radius: 3.0,
        };
        assert!(near(c.distance([5.0, 5.0]), -3.0));
        assert!(near(c.distance([8.0, 5.0]), 0.0));
        assert!(near(c.distance([10.0, 5.0]), 2.0));
        let r = Shape::RoundRect {
            center: [0.0, 0.0],
            half: [4.0, 2.0],
            radius: 1.0,
        };
        assert!(near(r.distance([4.0, 0.0]), 0.0));
        assert!(near(r.distance([0.0, 0.0]), -2.0));
        // The corner is rounded: the box corner is outside by sqrt(2) - 1 along the diagonal.
        assert!(near(r.distance([4.0, 2.0]), 2.0f32.sqrt() - 1.0));
    }

    #[test]
    fn line_has_round_caps() {
        let l = Shape::Line {
            a: [0.0, 0.0],
            b: [10.0, 0.0],
            half_width: 1.0,
        };
        assert!(near(l.distance([5.0, 0.0]), -1.0));
        assert!(near(l.distance([5.0, 1.0]), 0.0));
        assert!(near(l.distance([11.0, 0.0]), 0.0));
        assert!(near(l.distance([-3.0, 0.0]), 2.0));
    }

    #[test]
    fn arc_covers_its_sweep_only() {
        // A quarter ring from 0 to 90 degrees (right to down).
        let a = Shape::Arc {
            center: [0.0, 0.0],
            radius: 10.0,
            half_width: 1.0,
            start_deg: 0.0,
            sweep_deg: 90.0,
        };
        assert!(a.distance([7.07, 7.07]) < -0.9); // on the ring at 45 degrees
        assert!(a.distance([-7.07, -7.07]) > 5.0); // the opposite side is empty
        assert!(near(a.distance([11.0, 0.0]), 0.0)); // the edge of the stroke at the start
        assert!(a.distance([10.0, -1.5]) > 0.0 && a.distance([10.0, -1.5]) < 1.0); // round cap
        let full = Shape::Arc {
            center: [0.0, 0.0],
            radius: 10.0,
            half_width: 1.0,
            start_deg: 0.0,
            sweep_deg: 360.0,
        };
        assert!(full.distance([-10.0, 0.0]) < -0.9);
    }

    #[test]
    fn polygon_is_signed() {
        let tri = Shape::Polygon(vec![[0.0, 0.0], [10.0, 0.0], [0.0, 10.0]]);
        assert!(tri.distance([2.0, 2.0]) < 0.0);
        assert!(near(tri.distance([2.0, 2.0]), -2.0));
        assert!(near(tri.distance([-3.0, 0.0]), 3.0));
        assert!(tri.distance([9.0, 9.0]) > 0.0);
    }
}

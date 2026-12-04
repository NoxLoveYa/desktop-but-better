//! Rasterises shape operations to antialiased coverage, one sample per pixel centre: the
//! coverage of a pixel is how far its centre lies inside the outline, in pixels, clamped to
//! one pixel of ramp. Exact for straight and circular edges at any size.

use super::shape::{Op, Vec2};

/// Coverage (0 to 255, row by row from the top) of `ops` on a `px` by `px` image. The shapes
/// live on a square grid of `grid` units a side that is stretched over the whole image, so the
/// same shapes rasterise sharply at 12 px and at 400 px. `px` is clamped to `1..=2048`.
pub fn coverage(ops: &[Op], grid: f32, px: u32) -> Vec<u8> {
    let px = px.clamp(1, 2048) as usize;
    let scale = px as f32 / grid;
    let mut out = Vec::with_capacity(px * px);
    for y in 0..px {
        for x in 0..px {
            let p: Vec2 = [(x as f32 + 0.5) / scale, (y as f32 + 0.5) / scale];
            let mut distance = f32::MAX;
            for op in ops {
                match op {
                    Op::Add(shape) => distance = distance.min(shape.distance(p)),
                    Op::Sub(shape) => distance = distance.max(-shape.distance(p)),
                }
            }
            let covered = (0.5 - distance * scale).clamp(0.0, 1.0);
            out.push((covered * 255.0 + 0.5) as u8);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::glyph::shape::Shape;

    fn disc() -> Vec<Op> {
        vec![Op::Add(Shape::Circle {
            center: [12.0, 12.0],
            radius: 6.0,
        })]
    }

    #[test]
    fn coverage_is_solid_inside_empty_outside_and_soft_on_the_edge() {
        let px = 48;
        let c = coverage(&disc(), 24.0, px);
        assert_eq!(c.len(), (px * px) as usize);
        assert_eq!(c[(24 * px + 24) as usize], 255);
        assert_eq!(c[0], 0);
        assert!(c.iter().any(|&v| v > 0 && v < 255));
    }

    #[test]
    fn area_follows_the_size() {
        // A disc of radius 6 on a 24 grid covers pi * 36 / 576 of the image at any size.
        for px in [16u32, 32, 100] {
            let c = coverage(&disc(), 24.0, px);
            let area: f32 = c.iter().map(|&v| f32::from(v) / 255.0).sum();
            let expected = std::f32::consts::PI * 36.0 / 576.0 * (px * px) as f32;
            assert!(
                (area / expected - 1.0).abs() < 0.03,
                "{px}: {area} vs {expected}"
            );
        }
    }

    #[test]
    fn sub_cuts_a_hole() {
        let mut ops = disc();
        ops.push(Op::Sub(Shape::Circle {
            center: [12.0, 12.0],
            radius: 3.0,
        }));
        let px = 48;
        let c = coverage(&ops, 24.0, px);
        assert_eq!(c[(24 * px + 24) as usize], 0);
        assert_eq!(c[(24 * px + 24 + 9) as usize], 255);
    }
}

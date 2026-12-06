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
mod tests;

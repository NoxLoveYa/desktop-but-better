//! The brightness glyph (the display item): a half-filled disc with eight rays.

use super::super::shape::{Op, Shape};
use super::{circle, polar, rays, C};

/// Outer radius of the disc.
const DISC: f32 = 5.0;
/// Inner radius of the disc's outline: a stroke 1.6 units wide, as thick as the speaker's waves.
const DISC_INNER: f32 = 3.4;
/// Radius of the filled half, taken into the outline so the two meet without a seam.
const HALF: f32 = 4.2;

/// A disc whose left half is filled and whose right half is an outline, with eight short rays round it. The
/// drawing spans 1.7 to 22.3 on both axes, so no ink touches the border. It is not `Glyph::Sun`, the
/// light-scheme glyph of the menus.
pub(super) fn brightness() -> Vec<Op> {
    // The left half disc, from the top round through the left to the bottom.
    let half: Vec<_> = (0..=16)
        .map(|i| polar(HALF, 90.0 + 180.0 * i as f32 / 16.0))
        .collect();
    let mut ops = vec![
        Op::Add(circle(C, DISC)),
        Op::Sub(circle(C, DISC_INNER)),
        Op::Add(Shape::Polygon(half)),
    ];
    ops.extend(rays(8, 7.6, 9.3, 1.0));
    ops
}

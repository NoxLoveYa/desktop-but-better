//! The battery glyphs: an outline with a fill of fifths and a mark (bolt, plug or alert) over it.

use super::super::shape::{Op, Shape, Vec2};
use super::{circle, line, round_rect};

/// What a battery carries besides its fill.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Mark {
    None,
    /// A lightning bolt over the fill (charging).
    Bolt,
    /// A plug over the fill (on mains power, not charging).
    Plug,
    /// An exclamation mark in the empty body (critical).
    Alert,
}

/// The centre of the battery's body.
const BATTERY_C: Vec2 = [11.3, 12.0];
/// The bolt's corners around [`BATTERY_C`], at the size that fits inside the body with its halo.
const BOLT: [Vec2; 6] = [
    [1.3, -3.8],
    [-2.5, 0.7],
    [-0.1, 0.7],
    [-1.3, 3.8],
    [2.5, -0.7],
    [0.1, -0.7],
];
/// How much of the bolt's full size is drawn.
const BOLT_SCALE: f32 = 0.82;

/// A battery lying on its side: an outline, the terminal on the right, a fill of `fill` fifths (0 to 5) growing from
/// the left, and a [`Mark`] over it with a gap around it so it reads on the fill. The drawing spans 2.2 to 22.3 on x.
pub(super) fn battery(fill: u8, mark: Mark) -> Vec<Op> {
    let mut ops = vec![
        Op::Add(round_rect(BATTERY_C, [9.1, 5.4], 2.2)),
        Op::Sub(round_rect(BATTERY_C, [7.8, 4.1], 1.1)),
        Op::Add(round_rect([21.2, 12.0], [1.1, 2.3], 0.8)),
    ];
    if fill > 0 {
        // The room inside the outline, one stroke's gap in: 4.7 to 17.9 on x.
        let width = 13.2 * f32::from(fill.min(5)) / 5.0;
        ops.push(Op::Add(round_rect(
            [4.7 + width / 2.0, 12.0],
            [width / 2.0, 2.9],
            0.7,
        )));
    }
    match mark {
        Mark::None => {}
        Mark::Bolt => {
            let corners: Vec<Vec2> = BOLT
                .iter()
                .map(|p| {
                    [
                        BATTERY_C[0] + p[0] * BOLT_SCALE,
                        BATTERY_C[1] + p[1] * BOLT_SCALE,
                    ]
                })
                .collect();
            for (i, a) in corners.iter().enumerate() {
                ops.push(Op::Sub(Shape::Line {
                    a: *a,
                    b: corners[(i + 1) % corners.len()],
                    half_width: 0.85,
                }));
            }
            ops.push(Op::Add(Shape::Polygon(corners)));
        }
        Mark::Plug => {
            let prongs = [[10.2, 9.4], [12.4, 9.4]];
            ops.push(Op::Sub(round_rect([11.3, 12.7], [3.5, 2.5], 1.4)));
            for p in prongs {
                ops.push(Op::Sub(Shape::Line {
                    a: p,
                    b: [p[0], 11.2],
                    half_width: 1.2,
                }));
            }
            ops.push(Op::Sub(Shape::Line {
                a: [11.3, 14.0],
                b: [11.3, 15.2],
                half_width: 1.2,
            }));
            ops.push(Op::Add(round_rect([11.3, 12.7], [2.3, 1.5], 0.8)));
            for p in prongs {
                ops.push(line(p, [p[0], 11.2], 0.55));
            }
            ops.push(line([11.3, 14.0], [11.3, 15.2], 0.6));
        }
        Mark::Alert => {
            ops.push(line([11.3, 9.2], [11.3, 12.4], 0.9));
            ops.push(Op::Add(circle([11.3, 14.6], 1.0)));
        }
    }
    ops
}

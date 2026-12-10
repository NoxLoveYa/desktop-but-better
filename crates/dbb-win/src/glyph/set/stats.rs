//! The glyphs of the stats item (`docs/status-items-extra.md` 6.4 and 7): a chip (CPU), a graphics card (GPU), a memory
//! stick (RAM) and a thermometer. Same grid and stroke weight as the rest of [`super`]; every drawing stays inside 2.3 to
//! 21.7, which the border test wants at 11 px.

use super::{circle, line, round_rect, turn, C};
use crate::glyph::{shape::Op, Glyph};

/// The thickness of the wall of an outline, as the set's other outlines have it.
const WALL: f32 = 1.5;

/// The drawing of one of the stats glyphs.
pub(super) fn ops(glyph: Glyph) -> Vec<Op> {
    match glyph {
        Glyph::StatCpu => cpu(),
        Glyph::StatGpu => gpu(),
        Glyph::StatMemory => memory(),
        Glyph::StatTemp => thermometer(),
        _ => unreachable!("not a stats glyph: {glyph:?}"),
    }
}

/// A rounded outline: the same shape one wall narrower is cut out of it.
fn outline(center: [f32; 2], half: [f32; 2], radius: f32) -> Vec<Op> {
    vec![
        Op::Add(round_rect(center, half, radius)),
        Op::Sub(round_rect(
            center,
            [half[0] - WALL, half[1] - WALL],
            (radius - WALL).max(0.3),
        )),
    ]
}

/// A chip: a square outline with a smaller filled square inside it and two pins on each of the four sides.
fn cpu() -> Vec<Op> {
    let mut ops = outline(C, [5.6, 5.6], 1.6);
    ops.push(Op::Add(round_rect(C, [2.3, 2.3], 0.6)));
    for turns in 0..4 {
        for offset in [-2.6, 2.6] {
            ops.push(line(
                turn([C[0] + offset, 6.8], turns),
                turn([C[0] + offset, 3.2], turns),
                0.8,
            ));
        }
    }
    ops
}

/// A graphics card: a wide outline with two fan rings in it, and a connector bar under it.
fn gpu() -> Vec<Op> {
    let mut ops = outline([12.0, 10.8], [9.4, 5.6], 2.0);
    for x in [8.2, 15.8] {
        ops.push(Op::Add(circle([x, 10.8], 2.9)));
        ops.push(Op::Sub(circle([x, 10.8], 1.5)));
    }
    ops.push(Op::Add(round_rect([12.0, 19.0], [5.5, 1.1], 0.6)));
    ops
}

/// A memory stick: a long outline with three chips in it, contact teeth under it in two groups and a notch in its bottom
/// edge between them.
fn memory() -> Vec<Op> {
    let mut ops = outline([12.0, 11.0], [9.4, 4.8], 1.2);
    for x in [7.2, 12.0, 16.8] {
        ops.push(Op::Add(round_rect([x, 11.0], [1.6, 1.6], 0.5)));
    }
    ops.push(Op::Sub(round_rect([12.0, 15.8], [0.9, 1.6], 0.0)));
    for x in [5.2, 7.8, 16.2, 18.8] {
        ops.push(line([x, 15.8], [x, 19.4], 0.75));
    }
    ops
}

/// A thermometer: a solid tube over a bulb, with two ticks on its right. It is narrow, and the bar draws it smaller than
/// the other three.
fn thermometer() -> Vec<Op> {
    vec![
        line([10.6, 5.0], [10.6, 14.0], 2.3),
        Op::Add(circle([10.6, 16.4], 5.0)),
        line([15.0, 7.0], [17.5, 7.0], 0.85),
        line([15.0, 10.6], [17.5, 10.6], 0.85),
    ]
}

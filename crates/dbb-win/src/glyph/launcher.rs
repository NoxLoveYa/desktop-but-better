//! The glyphs of the Start launcher (search, sign out, sleep, the update power rows, calculator, file, Control Panel) on
//! the same 24 by 24 grid and in the same drawing language as [`super::set`]: strokes with round caps and a half width of
//! 1.0 to 1.2, filled shapes with small round corners. The launcher's other icons reuse the set: power is `Quit`, lock
//! is `Lock`, restart is `Restart`, folder is `Folder`, the gear is `Gear` and the Windows button is `Windows`.

use super::{
    set::{circle, line, path, round_rect},
    shape::{Op, Shape, Vec2},
    Glyph,
};

/// Half width of the normal stroke, as in the rest of the set.
const HW: f32 = 1.2;
/// Half width of the thin strokes (the lines of text on the page, the knobs' rails).
const THIN: f32 = 0.9;

/// A ring and a handle running down to the right.
fn search() -> Vec<Op> {
    vec![
        Op::Add(circle([10.4, 10.4], 6.8)),
        Op::Sub(circle([10.4, 10.4], 5.1)),
        line([15.4, 15.4], [20.2, 20.2], 1.3),
    ]
}

/// A door frame open on the right and an arrow leaving through it.
fn sign_out() -> Vec<Op> {
    let mut ops = path(&[[10.0, 4.6], [5.6, 4.6], [5.6, 19.4], [10.0, 19.4]], HW);
    ops.push(line([10.4, 12.0], [19.6, 12.0], HW));
    ops.extend(path(&[[15.8, 8.2], [19.6, 12.0], [15.8, 15.8]], HW));
    ops
}

/// A big and a small "z": a sleeping computer.
fn sleep() -> Vec<Op> {
    let mut ops = path(&[[5.0, 5.0], [12.2, 5.0], [5.0, 13.0], [12.2, 13.0]], HW);
    ops.extend(path(
        &[[14.2, 13.8], [19.6, 13.8], [14.2, 19.8], [19.6, 19.8]],
        1.0,
    ));
    ops
}

/// The centre and the radius of the disc that marks "installs updates first".
const BADGE: Vec2 = [17.6, 17.6];
const BADGE_RADIUS: f32 = 4.3;

/// `base` with a badge in its lower right corner: a disc with a down arrow cut out of it, in a gap that keeps it apart
/// from the drawing under it.
fn badged(mut base: Vec<Op>) -> Vec<Op> {
    base.push(Op::Sub(circle(BADGE, BADGE_RADIUS + 1.2)));
    base.push(Op::Add(circle(BADGE, BADGE_RADIUS)));
    base.push(Op::Sub(Shape::Line {
        a: [BADGE[0], BADGE[1] - 2.1],
        b: [BADGE[0], BADGE[1] + 1.9],
        half_width: 0.6,
    }));
    for side in [-1.7f32, 1.7] {
        base.push(Op::Sub(Shape::Line {
            a: [BADGE[0] + side, BADGE[1] + 0.2],
            b: [BADGE[0], BADGE[1] + 1.9],
            half_width: 0.6,
        }));
    }
    base
}

/// A calculator: the body outline, the display and two rows of three keys.
fn calculator() -> Vec<Op> {
    let mut ops = vec![
        Op::Add(round_rect([12.0, 12.0], [6.8, 8.6], 2.0)),
        Op::Sub(round_rect([12.0, 12.0], [5.4, 7.2], 1.0)),
        Op::Add(round_rect([12.0, 7.8], [3.5, 1.3], 0.6)),
    ];
    for y in [12.6, 16.2] {
        for x in [9.0, 12.0, 15.0] {
            ops.push(Op::Add(circle([x, y], 1.0)));
        }
    }
    ops
}

/// A page with a folded corner and two lines of text.
fn file() -> Vec<Op> {
    let mut ops = path(
        &[
            [7.2, 4.6],
            [13.8, 4.6],
            [17.4, 8.2],
            [17.4, 19.4],
            [7.2, 19.4],
            [7.2, 4.6],
        ],
        1.1,
    );
    ops.extend(path(&[[13.8, 4.6], [13.8, 8.2], [17.4, 8.2]], 1.0));
    ops.push(line([10.0, 13.0], [14.6, 13.0], THIN));
    ops.push(line([10.0, 16.0], [14.6, 16.0], THIN));
    ops
}

/// Three sliders: a rail and a knob each, the knobs at different places.
fn control_panel() -> Vec<Op> {
    let rows = [(7.0, 8.0), (12.0, 15.6), (17.0, 10.4)];
    let mut ops: Vec<Op> = rows
        .iter()
        .map(|&(y, _)| line([4.6, y], [19.4, y], THIN))
        .collect();
    for (y, x) in rows {
        ops.push(Op::Sub(circle([x, y], 3.3)));
        ops.push(Op::Add(circle([x, y], 2.3)));
    }
    ops
}

/// The drawing of one of the launcher glyphs.
pub(super) fn ops(glyph: Glyph) -> Vec<Op> {
    match glyph {
        Glyph::Search => search(),
        Glyph::SignOut => sign_out(),
        Glyph::Sleep => sleep(),
        Glyph::UpdateRestart => badged(Glyph::Restart.ops()),
        Glyph::UpdateShutDown => badged(Glyph::Quit.ops()),
        Glyph::Calculator => calculator(),
        Glyph::File => file(),
        Glyph::ControlPanel => control_panel(),
        other => unreachable!("{other:?} is not a launcher glyph"),
    }
}

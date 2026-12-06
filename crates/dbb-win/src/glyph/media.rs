//! The media glyphs (transport buttons, shuffle, repeat, music note) on the same 24 by 24 grid and in
//! the same drawing language as [`super::set`]: filled shapes with small round corners, strokes with
//! round caps and a half width of 1.0 to 1.2.

use super::{
    Glyph,
    set::{GRID, circle, line, path, round_rect},
    shape::{Op, Shape, Vec2},
};

/// Half width of the thin strokes (shuffle, repeat, the flag of the note), as in the speaker waves.
const THIN: f32 = 1.0;
/// Top and bottom of the transport shapes: 14 units high, the height of a pause bar.
const TOP: f32 = 5.0;
const BOTTOM: f32 = 19.0;

/// A triangle with corners rounded by `radius`: the triangle pulled in by `radius` on every side, filled, plus a
/// stroke of that half width along its edges.
fn rounded_triangle(pts: [Vec2; 3], radius: f32) -> Vec<Op> {
    let dist = |a: Vec2, b: Vec2| (a[0] - b[0]).hypot(a[1] - b[1]);
    let (la, lb, lc) = (
        dist(pts[1], pts[2]),
        dist(pts[0], pts[2]),
        dist(pts[0], pts[1]),
    );
    let perimeter = la + lb + lc;
    let incenter = [
        (la * pts[0][0] + lb * pts[1][0] + lc * pts[2][0]) / perimeter,
        (la * pts[0][1] + lb * pts[1][1] + lc * pts[2][1]) / perimeter,
    ];
    let area = ((pts[1][0] - pts[0][0]) * (pts[2][1] - pts[0][1])
        - (pts[2][0] - pts[0][0]) * (pts[1][1] - pts[0][1]))
        .abs()
        / 2.0;
    let keep = 1.0 - radius / (2.0 * area / perimeter);
    let inner = pts.map(|p| {
        [
            incenter[0] + (p[0] - incenter[0]) * keep,
            incenter[1] + (p[1] - incenter[1]) * keep,
        ]
    });
    let mut ops = vec![Op::Add(Shape::Polygon(inner.to_vec()))];
    for i in 0..3 {
        ops.push(line(inner[i], inner[(i + 1) % 3], radius));
    }
    ops
}

/// The play triangle, pointing right. It sits right of the box centre: its weight is at the base, so the box
/// centre is left of the middle of its width.
fn play() -> Vec<Op> {
    rounded_triangle([[7.4, TOP - 0.8], [7.4, BOTTOM + 0.8], [20.5, 12.0]], 1.3)
}

fn pause() -> Vec<Op> {
    [9.0, 15.0]
        .into_iter()
        .map(|x| Op::Add(round_rect([x, 12.0], [1.7, 7.0], 1.0)))
        .collect()
}

/// A triangle pointing right with a bar after it (next), or its mirror image (previous).
fn skip(next: bool) -> Vec<Op> {
    let mut ops = rounded_triangle([[4.2, TOP], [4.2, BOTTOM], [15.7, 12.0]], 1.1);
    ops.push(Op::Add(round_rect([18.8, 12.0], [1.3, 7.0], 0.9)));
    if !next {
        mirror(&mut ops);
    }
    ops
}

/// Every shape turned over left to right around the middle of the grid.
fn mirror(ops: &mut [Op]) {
    let flip = |p: &mut Vec2| p[0] = GRID - p[0];
    for op in ops {
        let (Op::Add(shape) | Op::Sub(shape)) = op;
        match shape {
            Shape::Circle { center, .. } | Shape::RoundRect { center, .. } => flip(center),
            Shape::Line { a, b, .. } => {
                flip(a);
                flip(b);
            }
            Shape::Polygon(points) => points.iter_mut().for_each(flip),
            Shape::Arc { .. } => unreachable!("the skip glyphs have no arcs"),
        }
    }
}

/// An arrow head with its tip at `tip`, pointing along x by `dir` (1.0 right, -1.0 left).
fn head(tip: Vec2, dir: f32) -> Vec<Op> {
    rounded_triangle(
        [
            [tip[0] - dir * 3.8, tip[1] - 3.1],
            tip,
            [tip[0] - dir * 3.8, tip[1] + 3.1],
        ],
        0.5,
    )
}

/// Two arrows that cross: one climbs from the bottom left, the other falls from the top left; where they cross, the
/// one that climbs is in front, with a gap cut in the other.
fn shuffle() -> Vec<Op> {
    let falling = [[3.8, 6.6], [8.0, 6.6], [15.0, 17.2], [17.8, 17.2]];
    let climbing = [[3.8, 17.2], [8.0, 17.2], [15.0, 6.6], [17.8, 6.6]];
    let mut ops = path(&falling, THIN);
    ops.extend(head([21.0, 17.2], 1.0));
    for pair in climbing.windows(2) {
        ops.push(Op::Sub(Shape::Line {
            a: pair[0],
            b: pair[1],
            half_width: THIN + 1.1,
        }));
    }
    ops.extend(path(&climbing, THIN));
    ops.extend(head([21.0, 6.6], 1.0));
    ops
}

/// Two arrows round a loop, the top one running right and the bottom one left; with `one` a "1" in the middle.
fn repeat(one: bool) -> Vec<Op> {
    let corner = 3.8;
    let (top, bottom) = (6.2, 17.8);
    let mut ops = vec![
        Op::Add(Shape::Arc {
            center: [4.4 + corner, top + corner],
            radius: corner,
            half_width: THIN,
            start_deg: 180.0,
            sweep_deg: 90.0,
        }),
        Op::Add(Shape::Arc {
            center: [19.6 - corner, bottom - corner],
            radius: corner,
            half_width: THIN,
            start_deg: 0.0,
            sweep_deg: 90.0,
        }),
    ];
    ops.extend(path(&[[4.4, top + corner], [4.4, 12.0]], THIN));
    ops.extend(path(&[[19.6, bottom - corner], [19.6, 12.0]], THIN));
    ops.extend(path(&[[4.4 + corner, top], [18.0, top]], THIN));
    ops.extend(path(&[[19.6 - corner, bottom], [6.0, bottom]], THIN));
    ops.extend(head([21.2, top], 1.0));
    ops.extend(head([2.8, bottom], -1.0));
    if one {
        ops.extend(path(&[[10.7, 10.8], [12.3, 9.4], [12.3, 14.6]], THIN));
    }
    ops
}

/// An eighth note: a head, a stem and a flag.
fn music_note() -> Vec<Op> {
    let mut ops = vec![
        Op::Add(circle([9.0, 17.6], 3.5)),
        line([11.9, 17.0], [11.9, 5.2], 1.1),
    ];
    ops.extend(path(&[[11.9, 5.2], [16.8, 8.2], [17.6, 12.0]], 1.1));
    ops
}

/// The drawing of one of the media glyphs.
pub(super) fn ops(glyph: Glyph) -> Vec<Op> {
    match glyph {
        Glyph::MediaPrevious => skip(false),
        Glyph::MediaPlay => play(),
        Glyph::MediaPause => pause(),
        Glyph::MediaNext => skip(true),
        Glyph::Shuffle => shuffle(),
        Glyph::Repeat => repeat(false),
        Glyph::RepeatOne => repeat(true),
        Glyph::MusicNote => music_note(),
        other => unreachable!("{other:?} is not a media glyph"),
    }
}

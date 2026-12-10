//! The glyphs of the Sound popover and the microphone item: microphone, the output device kinds, hide and ignore buttons.
//! Same 24 by 24 grid and drawing language as [`super`]: strokes with round caps and a half width of about 1.0 to 1.2,
//! filled shapes with small round corners, a slash cut out of the drawing with a gap when something is off.

use super::super::shape::{Op, Shape, Vec2};
use super::{circle, line, path, polar, restart, round_rect, Glyph, C, HW};

/// A microphone: a capsule, the cup round it, a stem and a foot.
fn mic() -> Vec<Op> {
    let mut ops = vec![
        Op::Add(round_rect([12.0, 8.2], [3.0, 5.0], 3.0)),
        Op::Add(Shape::Arc {
            center: [12.0, 10.5],
            radius: 6.5,
            half_width: 1.0,
            start_deg: 0.0,
            sweep_deg: 180.0,
        }),
    ];
    ops.push(line([12.0, 17.0], [12.0, 20.4], 1.0));
    ops.push(line([8.6, 20.4], [15.4, 20.4], 1.0));
    ops
}

/// `ops` cut by a diagonal slash from the upper left to the lower right, with a gap on each side of it.
fn slashed(mut ops: Vec<Op>) -> Vec<Op> {
    let (a, b) = ([4.5, 4.5], [19.5, 19.5]);
    ops.push(Op::Sub(Shape::Line {
        a,
        b,
        half_width: 2.4,
    }));
    ops.push(line(a, b, 1.0));
    ops
}

/// The headband and the two ear cups.
fn headphones() -> Vec<Op> {
    vec![
        Op::Add(Shape::Arc {
            center: [12.0, 13.0],
            radius: 8.0,
            half_width: HW,
            start_deg: 180.0,
            sweep_deg: 180.0,
        }),
        Op::Add(round_rect([4.8, 15.6], [2.2, 3.8], 1.2)),
        Op::Add(round_rect([19.2, 15.6], [2.2, 3.8], 1.2)),
    ]
}

/// Headphones with a boom microphone curling from the left cup.
fn headset() -> Vec<Op> {
    let mut ops = headphones();
    ops.extend(path(&[[4.8, 19.2], [5.6, 20.7], [9.4, 20.7]], 1.0));
    ops.push(Op::Add(round_rect([11.4, 20.7], [1.7, 1.2], 0.7)));
    ops
}

/// A loudspeaker cabinet: an outline with a tweeter above and a ringed woofer below.
fn speaker_device() -> Vec<Op> {
    vec![
        Op::Add(round_rect(C, [6.4, 8.8], 2.2)),
        Op::Sub(round_rect(C, [5.2, 7.6], 1.1)),
        Op::Add(circle([12.0, 7.6], 1.3)),
        Op::Add(circle([12.0, 14.2], 3.4)),
        Op::Sub(circle([12.0, 14.2], 2.2)),
        Op::Add(circle([12.0, 14.2], 1.0)),
    ]
}

/// A monitor: the screen outline on a neck and a foot. Not the top bar's glyph: that one has no stand.
fn monitor() -> Vec<Op> {
    vec![
        Op::Add(round_rect([12.0, 10.8], [9.0, 6.6], 2.0)),
        Op::Sub(round_rect([12.0, 10.8], [7.7, 5.3], 1.0)),
        line([12.0, 16.8], [12.0, 20.0], 1.1),
        line([8.0, 20.2], [16.0, 20.2], 1.1),
    ]
}

/// A digital connector (the HDMI kind of plug): an outline with cut lower corners and three pins in it.
fn digital() -> Vec<Op> {
    let mut ops = path(
        &[
            [4.6, 8.0],
            [19.4, 8.0],
            [19.4, 13.2],
            [16.6, 16.8],
            [7.4, 16.8],
            [4.6, 13.2],
            [4.6, 8.0],
        ],
        1.1,
    );
    for x in [9.0, 12.0, 15.0] {
        ops.push(line([x, 11.0], [x, 12.6], 0.75));
    }
    ops
}

/// Layers: a filled diamond over two chevrons (a virtual device, with no hardware behind it).
fn virtual_device() -> Vec<Op> {
    let mut ops = vec![Op::Add(Shape::Polygon(vec![
        [12.0, 3.6],
        [20.4, 8.0],
        [12.0, 12.4],
        [3.6, 8.0],
    ]))];
    for apex in [16.4, 20.2] {
        ops.extend(path(
            &[[3.8, apex - 4.2], [12.0, apex], [20.2, apex - 4.2]],
            1.0,
        ));
    }
    ops
}

/// A screen with the cast waves in its lower left corner (a remote device).
fn remote() -> Vec<Op> {
    let base: Vec2 = [4.2, 19.0];
    let mut ops = path(
        &[
            [4.2, 8.0],
            [4.2, 5.4],
            [19.8, 5.4],
            [19.8, 19.0],
            [15.0, 19.0],
        ],
        1.1,
    );
    ops.push(Op::Add(circle(base, 1.3)));
    for radius in [4.2, 8.0] {
        ops.push(Op::Add(Shape::Arc {
            center: base,
            radius,
            half_width: 1.0,
            start_deg: -90.0,
            sweep_deg: 90.0,
        }));
    }
    ops
}

/// An eye: a lens of two arcs (each `sagitta` high over the 18 unit chord) and a round pupil.
fn eye() -> Vec<Op> {
    let (half_chord, sagitta): (f32, f32) = (9.0, 6.0);
    let radius = (half_chord * half_chord + sagitta * sagitta) / (2.0 * sagitta);
    let offset = radius - sagitta;
    let edge = offset.atan2(half_chord).to_degrees();
    let sweep = 180.0 - 2.0 * edge;
    vec![
        Op::Add(Shape::Arc {
            center: [12.0, 12.0 + offset],
            radius,
            half_width: 1.1,
            start_deg: 180.0 + edge,
            sweep_deg: sweep,
        }),
        Op::Add(Shape::Arc {
            center: [12.0, 12.0 - offset],
            radius,
            half_width: 1.1,
            start_deg: edge,
            sweep_deg: sweep,
        }),
        Op::Add(circle(C, 2.7)),
    ]
}

/// A ring with a slash inside: ignore this one.
fn ignore() -> Vec<Op> {
    let (from, to) = (polar(8.0, 225.0), polar(8.0, 45.0));
    vec![
        Op::Add(circle(C, 9.5)),
        Op::Sub(circle(C, 7.4)),
        line(from, to, 1.1),
    ]
}

/// The restart arrow turned the other way (undo): [`restart`] mirrored left to right.
fn restore() -> Vec<Op> {
    let mirror = |p: Vec2| [24.0 - p[0], p[1]];
    restart()
        .into_iter()
        .map(|op| match op {
            Op::Add(Shape::Arc {
                center,
                radius,
                half_width,
                start_deg,
                sweep_deg,
            }) => Op::Add(Shape::Arc {
                center: mirror(center),
                radius,
                half_width,
                start_deg: 180.0 - (start_deg + sweep_deg),
                sweep_deg,
            }),
            Op::Add(Shape::Polygon(points)) => {
                Op::Add(Shape::Polygon(points.into_iter().map(mirror).collect()))
            }
            other => other,
        })
        .collect()
}

/// The drawing of one of the audio glyphs.
pub(super) fn ops(glyph: Glyph) -> Vec<Op> {
    match glyph {
        Glyph::Mic => mic(),
        Glyph::MicMuted => slashed(mic()),
        Glyph::Headphones => headphones(),
        Glyph::Headset => headset(),
        Glyph::SpeakerDevice => speaker_device(),
        Glyph::Monitor => monitor(),
        Glyph::Digital => digital(),
        Glyph::Virtual => virtual_device(),
        Glyph::Remote => remote(),
        Glyph::Eye => eye(),
        Glyph::EyeSlash => slashed(eye()),
        Glyph::Ignore => ignore(),
        Glyph::Restore => restore(),
        other => unreachable!("{other:?} is not an audio glyph"),
    }
}

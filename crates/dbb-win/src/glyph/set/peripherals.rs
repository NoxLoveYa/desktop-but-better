//! The glyphs of the status items for Bluetooth (the rune in three states) and of the paired device kinds listed in its
//! popover. Same grid and stroke weight as the rest of [`super`]. At 11 px the border test wants about 2.2 units of
//! clear space, so every drawing stays inside 2.3 to 21.7.

use super::{circle, line, path, round_rect, C, HW};
use crate::glyph::{
    shape::{Op, Shape, Vec2},
    Glyph,
};

/// Half width of the thin strokes (a mouse wheel, a space bar).
const THIN: f32 = 0.8;

/// The drawing of one of the peripheral glyphs.
pub(super) fn ops(glyph: Glyph) -> Vec<Op> {
    match glyph {
        Glyph::Bluetooth => rune(),
        Glyph::BluetoothOff => bluetooth_off(),
        Glyph::BluetoothConnected => bluetooth_connected(),
        Glyph::Headphones => headphones(),
        Glyph::Gamepad => gamepad(),
        Glyph::Mouse => mouse(),
        Glyph::KeyboardDevice => keyboard_device(),
        Glyph::Phone => phone(),
        Glyph::DeviceOther => device_other(),
        _ => unreachable!("not a peripheral glyph: {glyph:?}"),
    }
}

/// The thickness of the wall of an outline, as in the set's other outlines (1.3 to 1.5 units; a little more here, so
/// the thin walls still show at 11 px).
const WALL: f32 = 1.6;

/// A rounded outline: the shape with the same shape, one wall narrower, cut out of it.
fn outline(center: Vec2, half: Vec2, radius: f32) -> Vec<Op> {
    vec![
        Op::Add(round_rect(center, half, radius)),
        Op::Sub(round_rect(
            center,
            [half[0] - WALL, half[1] - WALL],
            (radius - WALL).max(0.3),
        )),
    ]
}

/// The Bluetooth rune as a stroked path: a vertical, and two folded diagonals that meet on it at the top and bottom.
fn rune() -> Vec<Op> {
    let mut ops = path(&[[12.0, 3.6], [12.0, 20.4]], HW);
    ops.extend(path(&[[7.3, 7.8], [16.7, 16.2], [12.0, 20.4]], HW));
    ops.extend(path(&[[7.3, 16.2], [16.7, 7.8], [12.0, 3.6]], HW));
    ops
}

/// The rune with a slash, and the rune cut away one unit round the slash.
fn bluetooth_off() -> Vec<Op> {
    let mut ops = rune();
    let (a, b) = ([4.0, 4.0], [20.0, 20.0]);
    ops.push(Op::Sub(Shape::Line {
        a,
        b,
        half_width: 2.2,
    }));
    ops.push(line(a, b, 1.0));
    ops
}

/// The rune between two dots (the radio is on and a device is connected).
fn bluetooth_connected() -> Vec<Op> {
    let mut ops = rune();
    ops.push(Op::Add(circle([4.5, 12.0], 1.4)));
    ops.push(Op::Add(circle([19.5, 12.0], 1.4)));
    ops
}

/// A headband over two ear cups.
fn headphones() -> Vec<Op> {
    let mut ops = vec![Op::Add(Shape::Arc {
        center: [12.0, 14.2],
        radius: 7.5,
        half_width: HW,
        start_deg: 200.0,
        sweep_deg: 140.0,
    })];
    for x in [5.2, 18.8] {
        ops.push(Op::Add(round_rect([x, 15.4], [1.75, 3.0], 1.5)));
    }
    ops
}

/// A wide rounded body as an outline, a cross on its left and two buttons on its right.
fn gamepad() -> Vec<Op> {
    let mut ops = outline(C, [9.5, 5.5], 5.5);
    ops.extend(path(&[[6.2, 12.0], [9.8, 12.0]], 0.7));
    ops.extend(path(&[[8.0, 10.2], [8.0, 13.8]], 0.7));
    ops.push(Op::Add(circle([15.2, 13.2], 1.0)));
    ops.push(Op::Add(circle([17.4, 10.8], 1.0)));
    ops
}

/// A tall rounded outline with the wheel's slot at the top.
fn mouse() -> Vec<Op> {
    let mut ops = outline(C, [5.0, 8.0], 5.0);
    ops.extend(path(&[[12.0, 7.6], [12.0, 10.2]], THIN));
    ops
}

/// A wide outline with two rows of keys and a space bar.
fn keyboard_device() -> Vec<Op> {
    let mut ops = outline(C, [9.5, 5.5], 2.0);
    for y in [9.9, 12.2] {
        for x in [7.5, 12.0, 16.5] {
            ops.push(Op::Add(circle([x, y], 0.7)));
        }
    }
    ops.extend(path(&[[8.0, 14.5], [16.0, 14.5]], 0.6));
    ops
}

/// A tall rounded outline with a short bar near the bottom.
fn phone() -> Vec<Op> {
    let mut ops = outline(C, [5.0, 9.0], 2.5);
    ops.extend(path(&[[10.4, 17.4], [13.6, 17.4]], THIN));
    ops
}

/// A rounded square outline with a dot in the middle: a device of no known kind.
fn device_other() -> Vec<Op> {
    let mut ops = outline(C, [7.0, 7.0], 3.0);
    ops.push(Op::Add(circle(C, 2.0)));
    ops
}

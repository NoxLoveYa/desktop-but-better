use super::*;

const PERIPHERALS: [Glyph; 9] = [
    Glyph::Bluetooth,
    Glyph::BluetoothOff,
    Glyph::BluetoothConnected,
    Glyph::Headphones,
    Glyph::Gamepad,
    Glyph::Mouse,
    Glyph::KeyboardDevice,
    Glyph::Phone,
    Glyph::DeviceOther,
];

/// A reader of the coverage of `glyph` at 96 px, at a point of the 24 by 24 grid.
fn at96(glyph: Glyph) -> impl Fn(f32, f32) -> u8 {
    let c = coverage(glyph, 96);
    move |x, y| c[(y * 4.0) as usize * 96 + (x * 4.0) as usize]
}

/// The bar's Bluetooth and device glyphs on the bar's colour, at the sizes the bar and the popover use; returns the `y`
/// below them.
pub(super) fn sheet_row(sheet: &mut Canvas, w: usize, mut y: usize) -> usize {
    y += 6;
    sheet.fill(0, y, w, 36, [62, 72, 92]);
    for (i, glyph) in PERIPHERALS.into_iter().enumerate() {
        for (j, px) in [20u32, 16].into_iter().enumerate() {
            let img = rasterize(glyph, px).unwrap();
            let at = [12 + i as i32 * 62 + j as i32 * 26, y as i32 + 8];
            sheet.blend(&img.rgba, img.size, at, [255, 255, 255], 1.0);
        }
    }
    y + 36
}

#[test]
fn peripheral_glyphs_rasterise_from_11_to_48_px_with_the_ink_inside_the_box() {
    for glyph in PERIPHERALS {
        for px in 11usize..=48 {
            let c = coverage(glyph, px as u32);
            assert!(c.iter().any(|&v| v > 160), "{glyph:?} {px}: nothing solid");
            assert!(
                c.iter().any(|&v| v > 0 && v < 255),
                "{glyph:?} {px}: no antialiased edge"
            );
            let border = (0..px).flat_map(|i| [i, (px - 1) * px + i, i * px, i * px + px - 1]);
            for i in border {
                assert_eq!(c[i], 0, "{glyph:?} {px}: ink on the border at {i}");
            }
        }
    }
}

#[test]
fn peripheral_glyphs_keep_the_margin_and_the_size_of_the_set() {
    for glyph in PERIPHERALS {
        let c = coverage(glyph, 96);
        let (mut lo, mut hi) = ([96usize; 2], [0usize; 2]);
        for (i, &v) in c.iter().enumerate() {
            if v > 0 {
                let (x, y) = (i % 96, i / 96);
                lo = [lo[0].min(x), lo[1].min(y)];
                hi = [hi[0].max(x + 1), hi[1].max(y + 1)];
            }
        }
        let units = |p: usize| p as f32 / 4.0;
        let (x0, y0, x1, y1) = (units(lo[0]), units(lo[1]), units(hi[0]), units(hi[1]));
        assert!(
            x0 >= 1.5 && y0 >= 1.5 && x1 <= 22.5 && y1 <= 22.5,
            "{glyph:?}: {x0} {y0} {x1} {y1}"
        );
        assert!(
            (x1 - x0).max(y1 - y0) >= 13.0,
            "{glyph:?} is too small: {} x {}",
            x1 - x0,
            y1 - y0
        );
    }
}

#[test]
fn the_rune_is_a_vertical_with_two_folds() {
    let at = at96(Glyph::Bluetooth);
    assert!(at(12.0, 6.0) > 200 && at(12.0, 18.0) > 200, "the vertical");
    // The diagonals cross the vertical in the middle, and the arms reach the left and the right.
    assert!(at(12.0, 12.0) > 200, "the crossing");
    assert!(at(7.4, 7.9) > 200 && at(7.4, 16.1) > 200, "the left arms");
    assert!(
        at(16.6, 7.9) > 200 && at(16.6, 16.1) > 200,
        "the right arms"
    );
    // The pockets between the vertical and the arms are empty.
    assert_eq!(at(9.0, 12.0), 0);
    assert_eq!(at(15.0, 12.0), 0);
    assert_eq!(at(9.6, 5.4), 0);
}

#[test]
fn bluetooth_off_has_a_slash_with_a_clear_band_on_both_sides() {
    let (off, on) = (at96(Glyph::BluetoothOff), at96(Glyph::Bluetooth));
    assert!(off(12.0, 12.0) > 200, "the slash is solid");
    assert!(
        off(6.0, 6.0) > 200 && off(18.0, 18.0) > 200,
        "the slash runs corner to corner"
    );
    // 1.6 units from the slash line is between its stroke (1.0) and the edge of the cut (2.2): no ink there, on either
    // side, along the whole slash. The same points on the plain rune do carry ink: the cut removes something.
    let d = 1.6 / 2f32.sqrt();
    let mut rune_ink = 0;
    for step in 0..=28 {
        let t = 5.0 + step as f32 * 0.5;
        for side in [-1.0f32, 1.0] {
            let (x, y) = (t + side * d, t - side * d);
            assert_eq!(off(x, y), 0, "ink in the cut band at ({x}, {y})");
            rune_ink += usize::from(on(x, y) > 128);
        }
    }
    assert!(rune_ink > 0, "the plain rune has ink where the band is cut");
    // Far from the slash the rune is unchanged: the top of the vertical and the lower right fold.
    assert!(off(12.0, 4.4) > 200 && on(12.0, 4.4) > 200);
    assert!(off(16.0, 8.4) > 200, "the upper right arm survives");
}

#[test]
fn bluetooth_connected_is_the_rune_between_two_dots() {
    let (with, plain) = (at96(Glyph::BluetoothConnected), at96(Glyph::Bluetooth));
    for x in [4.5, 19.5] {
        assert!(with(x, 12.0) > 200, "the dot at {x}");
        assert_eq!(plain(x, 12.0), 0, "no dot on the plain rune");
    }
    assert!(with(12.0, 6.0) > 200, "the rune is there");
    assert_eq!(with(9.0, 12.0), 0, "a gap between the dot and the rune");
}

#[test]
fn headphones_have_a_band_over_two_cups() {
    let at = at96(Glyph::Headphones);
    assert!(at(12.0, 6.7) > 200, "the top of the band");
    assert_eq!(at(12.0, 12.0), 0, "open between the cups");
    for x in [5.2, 18.8] {
        assert!(at(x, 15.4) > 200, "cup at {x}");
    }
    assert_eq!(at(5.2, 20.6), 0, "nothing under the cups");
}

#[test]
fn gamepad_has_a_cross_on_the_left_and_two_buttons_on_the_right() {
    let at = at96(Glyph::Gamepad);
    assert!(at(3.3, 12.0) > 200 && at(20.7, 12.0) > 200, "the walls");
    assert!(at(8.0, 12.0) > 200, "the cross");
    assert!(at(8.0, 10.4) > 128 && at(8.0, 13.6) > 128, "the cross arms");
    assert_eq!(at(6.4, 10.4), 0, "between the arms");
    assert!(at(15.2, 13.2) > 200 && at(17.4, 10.8) > 200, "the buttons");
    assert_eq!(at(12.0, 12.0), 0, "the middle is open");
}

#[test]
fn mouse_is_tall_with_a_wheel_slot_at_the_top() {
    let at = at96(Glyph::Mouse);
    assert!(at(7.8, 12.0) > 200 && at(16.2, 12.0) > 200, "the walls");
    assert!(at(12.0, 8.8) > 200, "the wheel");
    assert_eq!(at(12.0, 13.0), 0, "the belly is open");
    assert_eq!(at(12.0, 6.2), 0, "a gap between the wheel and the top wall");
    assert!(at(12.0, 4.6) > 200, "the top wall");
}

#[test]
fn keyboard_device_has_two_rows_of_keys_and_a_space_bar() {
    let at = at96(Glyph::KeyboardDevice);
    for y in [9.9, 12.2] {
        for x in [7.5, 12.0, 16.5] {
            assert!(at(x, y) > 200, "key ({x}, {y})");
        }
    }
    assert!(at(12.0, 14.5) > 200, "the space bar");
    assert_eq!(at(12.0, 11.05), 0, "between the rows");
    assert!(at(3.3, 12.0) > 200, "the wall");
}

#[test]
fn phone_is_a_tall_outline_with_a_bar_low_down() {
    let at = at96(Glyph::Phone);
    assert!(at(7.8, 12.0) > 200 && at(16.2, 12.0) > 200, "the walls");
    assert!(at(12.0, 17.4) > 200, "the bar");
    assert_eq!(at(12.0, 10.0), 0, "the screen is open");
    assert_eq!(at(12.0, 15.6), 0, "a gap above the bar");
}

#[test]
fn device_other_is_a_square_outline_with_a_dot() {
    let at = at96(Glyph::DeviceOther);
    assert!(at(12.0, 12.0) > 200, "the dot");
    assert_eq!(at(12.0, 9.5), 0, "open round the dot");
    assert!(at(5.6, 12.0) > 200 && at(12.0, 5.6) > 200, "the walls");
}

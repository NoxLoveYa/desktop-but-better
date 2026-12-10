use super::*;
use crate::text::{self, TextStyle};

const STATS: [Glyph; 4] = [
    Glyph::StatCpu,
    Glyph::StatGpu,
    Glyph::StatMemory,
    Glyph::StatTemp,
];

/// A reader of the coverage of `glyph` at 96 px, at a point of the 24 by 24 grid.
fn at96(glyph: Glyph) -> impl Fn(f32, f32) -> u8 {
    let c = coverage(glyph, 96);
    move |x, y| c[(y * 4.0) as usize * 96 + (x * 4.0) as usize]
}

/// The glyphs of the stats item beside the speaker and the Wi-Fi fan, as the bar draws them (20 and 16 px, the
/// thermometer at three quarters of the size), then the item itself (text style, with a Fahrenheit-wide temperature);
/// returns the `y` below them.
pub(super) fn sheet_rows(sheet: &mut Canvas, w: usize, mut y: usize) -> usize {
    let white = [255, 255, 255];
    y += 6;
    sheet.fill(0, y, w, 36, [62, 72, 92]);
    let row = [Glyph::Speaker3, Glyph::Wifi3].into_iter().chain(STATS);
    for (i, glyph) in row.enumerate() {
        for (j, px) in [20u32, 16].into_iter().enumerate() {
            let px = if glyph == Glyph::StatTemp {
                px * 3 / 4
            } else {
                px
            };
            let img = rasterize(glyph, px).unwrap();
            let at = [12 + i as i32 * 62 + j as i32 * 26, y as i32 + 8];
            sheet.blend(&img.rgba, img.size, at, white, 1.0);
        }
    }
    y += 36;
    // The item: a chip and its value, a gap, a card and its value, a divider, a thermometer and a dimmer value.
    y += 6;
    sheet.fill(0, y, w, 36, [62, 72, 92]);
    let mut x = put(sheet, [12, y as i32], (Glyph::StatCpu, 16), "12%", 1.0) + 8;
    x = put(sheet, [x, y as i32], (Glyph::StatGpu, 16), "40%", 1.0) + 5;
    // The divider is 1 px wide at 28 % ink, about 55 % of the text's height.
    let plate = [62.0, 72.0, 92.0];
    sheet.fill(
        x as usize,
        y + 14,
        1,
        8,
        plate.map(|p| (p * 0.72 + 255.0 * 0.28) as u8),
    );
    x = put(sheet, [x + 1, y as i32], (Glyph::StatTemp, 12), "62°", 0.62) + 16;
    put(sheet, [x, y as i32], (Glyph::StatMemory, 16), "41%", 1.0);
    y + 36
}

/// A glyph of `px` and its text in a 36 px high row at `at`, in white at `opacity`; returns the `x` after the text.
fn put(
    sheet: &mut Canvas,
    at: [i32; 2],
    (glyph, px): (Glyph, u32),
    label: &str,
    opacity: f32,
) -> i32 {
    let white = [255, 255, 255];
    let icon = rasterize(glyph, px).unwrap();
    let top = at[1] + (36 - px as i32) / 2;
    sheet.blend(&icon.rgba, icon.size, [at[0], top], white, opacity);
    let txt = text::rasterize(label, TextStyle::regular(13)).unwrap();
    let origin = [at[0] + px as i32 + 2, at[1] + (36 - txt.size[1] as i32) / 2];
    sheet.blend(&txt.rgba, txt.size, origin, white, opacity);
    origin[0] + txt.size[0] as i32 - 4
}

#[test]
fn stats_glyphs_rasterise_from_11_to_48_px_with_the_ink_inside_the_box() {
    for glyph in STATS {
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
fn stats_glyphs_keep_the_margin_and_the_size_of_the_set() {
    for glyph in STATS {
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
fn the_chip_is_an_outline_round_a_filled_square_with_pins_on_all_four_sides() {
    let at = at96(Glyph::StatCpu);
    assert!(at(12.0, 12.0) > 200, "the core");
    assert!(
        at(6.9, 12.0) > 200 && at(17.1, 12.0) > 200,
        "the side walls"
    );
    assert!(
        at(12.0, 6.9) > 200 && at(12.0, 17.1) > 200,
        "the top and bottom walls"
    );
    // Between the core and the wall the chip is open.
    assert_eq!(at(12.0, 8.2), 0);
    assert_eq!(at(8.2, 12.0), 0);
    // Two pins on each side, outside the outline, none between them.
    for offset in [-2.6, 2.6] {
        assert!(at(12.0 + offset, 4.5) > 200, "top pin {offset}");
        assert!(at(12.0 + offset, 19.5) > 200, "bottom pin {offset}");
        assert!(at(4.5, 12.0 + offset) > 200, "left pin {offset}");
        assert!(at(19.5, 12.0 + offset) > 200, "right pin {offset}");
    }
    assert_eq!(at(12.0, 4.5), 0, "no pin in the middle");
}

#[test]
fn the_card_has_two_fan_rings_and_a_bar_under_it() {
    let at = at96(Glyph::StatGpu);
    for x in [8.2, 15.8] {
        assert!(at(x, 10.8 - 2.2) > 200, "the ring at {x}");
        assert_eq!(at(x, 10.8), 0, "the hub of the fan at {x} is open");
    }
    assert!(at(3.4, 10.8) > 200 && at(20.6, 10.8) > 200, "the walls");
    assert!(at(12.0, 19.0) > 200, "the bar");
    assert_eq!(at(12.0, 17.15), 0, "a gap between the card and the bar");
    // The ring clears the wall.
    assert_eq!(at(4.7, 10.8), 0);
}

#[test]
fn the_stick_has_chips_teeth_and_a_notch_in_its_bottom_edge() {
    let at = at96(Glyph::StatMemory);
    for x in [7.2, 12.0, 16.8] {
        assert!(at(x, 11.0) > 200, "the chip at {x}");
    }
    assert_eq!(at(9.6, 11.0), 0, "open between the chips");
    for x in [5.2, 7.8, 16.2, 18.8] {
        assert!(at(x, 18.4) > 200, "the tooth at {x}");
    }
    assert_eq!(at(12.0, 18.4), 0, "no tooth under the notch");
    // The bottom wall is cut at the notch and solid beside it.
    assert_eq!(at(12.0, 15.0), 0, "the notch");
    assert!(
        at(9.0, 15.0) > 200 && at(15.0, 15.0) > 200,
        "the wall beside it"
    );
}

#[test]
fn the_thermometer_is_a_tube_over_a_bulb_with_ticks_on_its_right() {
    let at = at96(Glyph::StatTemp);
    assert!(at(10.6, 6.0) > 200, "the tube");
    assert!(at(10.6, 16.4) > 200, "the bulb");
    assert!(
        at(6.4, 16.4) > 200 && at(14.8, 16.4) > 200,
        "the bulb is wider than the tube"
    );
    assert_eq!(at(6.5, 8.0), 0, "the tube is narrow");
    assert!(at(16.2, 7.0) > 200 && at(16.2, 10.6) > 200, "the ticks");
    assert_eq!(at(16.2, 8.8), 0, "between the ticks");
}

#[test]
fn the_stats_glyphs_are_not_one_another() {
    for (i, a) in STATS.iter().enumerate() {
        for b in &STATS[i + 1..] {
            assert_ne!(coverage(*a, 48), coverage(*b, 48), "{a:?} and {b:?}");
        }
    }
}

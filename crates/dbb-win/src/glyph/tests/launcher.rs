use super::*;

const LAUNCHER: [Glyph; 8] = [
    Glyph::Search,
    Glyph::SignOut,
    Glyph::Sleep,
    Glyph::UpdateRestart,
    Glyph::UpdateShutDown,
    Glyph::Calculator,
    Glyph::File,
    Glyph::ControlPanel,
];

/// The coverage of `glyph` at 96 px, and a reader of it at a point of the 24 by 24 grid.
fn at96(glyph: Glyph) -> impl Fn(f32, f32) -> u8 {
    let c = coverage(glyph, 96);
    move |x, y| c[(y * 4.0) as usize * 96 + (x * 4.0) as usize]
}

fn ink(glyph: Glyph) -> u32 {
    coverage(glyph, 96).iter().map(|&v| u32::from(v)).sum()
}

#[test]
fn launcher_glyphs_rasterise_from_11_to_48_px_with_the_ink_inside_the_box() {
    for glyph in LAUNCHER {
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
fn launcher_glyphs_keep_the_margin_and_the_size_of_the_set() {
    for glyph in LAUNCHER {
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
fn search_is_a_ring_with_a_handle_to_the_lower_right() {
    let at = at96(Glyph::Search);
    // The ring is hollow, its wall is solid, the handle reaches the corner.
    assert_eq!(at(10.4, 10.4), 0);
    assert!(at(10.4 + 5.9, 10.4) > 200, "the wall of the ring");
    assert!(at(17.8, 17.8) > 200, "the handle");
    assert_eq!(at(4.0, 18.0), 0, "nothing under the ring on the left");
}

#[test]
fn sign_out_has_the_door_on_the_left_and_the_arrow_through_it() {
    let at = at96(Glyph::SignOut);
    assert!(at(5.6, 12.0) > 200, "the door frame");
    assert!(at(15.0, 12.0) > 200, "the arrow's shaft");
    assert!(at(19.4, 12.0) > 200, "the arrow's tip");
    assert_eq!(at(8.0, 12.0), 0, "inside the frame, left of the shaft");
    assert_eq!(at(14.0, 6.0), 0, "no frame on the right");
}

#[test]
fn sleep_has_a_big_z_up_left_and_a_small_one_down_right() {
    let c = coverage(Glyph::Sleep, 96);
    let sum = |x0: usize, x1: usize, y0: usize, y1: usize| -> u32 {
        (y0..y1)
            .flat_map(|y| (x0..x1).map(move |x| (x, y)))
            .map(|(x, y)| u32::from(c[y * 96 + x]))
            .sum()
    };
    let (big, small) = (sum(0, 56, 0, 56), sum(56, 96, 56, 96));
    assert!(small > 0, "the small z exists");
    assert!(big > small, "the first z is the bigger one: {big} {small}");
    assert_eq!(sum(56, 96, 0, 40), 0, "nothing up right");
}

#[test]
fn the_update_glyphs_are_their_base_with_a_badge_cut_by_an_arrow() {
    for (glyph, base) in [
        (Glyph::UpdateRestart, Glyph::Restart),
        (Glyph::UpdateShutDown, Glyph::Quit),
    ] {
        let (with, without) = (at96(glyph), at96(base));
        // The disc of the badge is solid left of its arrow, and the arrow is cut out of it.
        assert!(with(15.2, 17.6) > 200, "{glyph:?}: the disc");
        assert!(with(17.6, 18.2) < 64, "{glyph:?}: the arrow's shaft is cut");
        // The base drawing leaves the disc's gap clear around the badge.
        assert_ne!(coverage(glyph, 96), coverage(base, 96));
        assert!(ink(glyph) != ink(base), "{glyph:?}");
        // The rest of the base is there: a point of the base far from the badge keeps its ink.
        assert_eq!(with(4.6, 12.0) > 128, without(4.6, 12.0) > 128, "{glyph:?}");
    }
}

#[test]
fn calculator_has_a_display_and_two_rows_of_three_keys() {
    let at = at96(Glyph::Calculator);
    assert!(at(12.0, 7.8) > 200, "the display");
    assert_eq!(at(12.0, 10.4), 0, "between the display and the keys");
    for y in [12.6, 16.2] {
        for x in [9.0, 12.0, 15.0] {
            assert!(at(x, y) > 200, "key ({x}, {y})");
        }
    }
    assert!(at(5.9, 12.0) > 200, "the body's wall");
}

#[test]
fn file_has_a_cut_corner_and_two_lines_of_text() {
    let at = at96(Glyph::File);
    assert_eq!(at(16.8, 5.4), 0, "the corner is folded away");
    assert!(at(15.6, 8.2) > 200, "the fold");
    assert!(at(12.0, 13.0) > 200 && at(12.0, 16.0) > 200, "text lines");
    assert!(at(7.2, 12.0) > 200, "the page's edge");
}

#[test]
fn control_panel_is_three_rails_with_a_knob_each_at_another_place() {
    let at = at96(Glyph::ControlPanel);
    for (y, knob) in [(7.0, 8.0), (12.0, 15.6), (17.0, 10.4)] {
        assert!(at(knob, y) > 200, "knob at ({knob}, {y})");
        assert_eq!(at(knob + 2.8, y), 0, "the rail is cut round the knob");
        assert_eq!(at(knob, y + 2.8), 0, "nothing under the knob");
    }
    assert!(at(19.0, 7.0) > 128 && at(5.0, 17.0) > 128, "the rails");
    // Distinct from the gear.
    assert_ne!(coverage(Glyph::ControlPanel, 48), coverage(Glyph::Gear, 48));
}

use super::*;

/// Backdrop of the check A flat grey, 122 / 255.
const GREY: f32 = 122.0 / 255.0;

fn glass() -> GlassParams {
    GlassParams::default()
}

// Green level (0..255) of the pixel `k` px inside the middle of the top, bottom and left
// edge (negative k: outside), as `checks/edge.rs` walks them.
fn top(k: i32) -> f32 {
    255.0 * flat_composite(&glass(), GREY, [0.5, -80.0 + k as f32 + 0.5])
}
fn bottom(k: i32) -> f32 {
    255.0 * flat_composite(&glass(), GREY, [0.5, 80.0 - k as f32 - 0.5])
}
fn left(k: i32) -> f32 {
    255.0 * flat_composite(&glass(), GREY, [-200.0 + k as f32 + 0.5, 0.5])
}

#[test]
fn edge_profile_matches_the_hand_worked_numbers() {
    // docs/liquid-glass-look.md, check A: body 145 on G 122; top +74 / +44 / +18 / +7,
    // bottom +73 / +47 / +23 / +11, sides x0.50 / x0.82 / x0.99 (to about a level: the
    // doc's numbers are rounded by hand).
    let body = 255.0 * flat_composite(&glass(), GREY, [0.5, 0.5]);
    assert!((body - 145.0).abs() < 0.6, "{body}");
    for (k, want) in [(0, 74.0), (1, 44.0), (2, 18.0), (4, 5.0)] {
        let got = top(k) - body;
        assert!((got - want).abs() < 2.0, "top k={k}: {got} vs {want}");
    }
    for (k, want) in [(0, 73.0), (1, 47.0), (2, 23.0), (3, 11.0)] {
        let got = bottom(k) - body;
        assert!((got - want).abs() < 2.0, "bottom k={k}: {got} vs {want}");
    }
    for (k, want) in [(0, 0.50), (1, 0.82), (2, 0.99)] {
        let got = left(k) / body;
        assert!((got - want).abs() < 0.02, "left k={k}: {got} vs {want}");
    }
}

#[test]
fn film_darkens_outside_and_fades_out() {
    // Just below the glass the dark line and the shadow darken the backdrop; far below
    // (past the shadow's reach) it is untouched, as everywhere above the draw rect.
    assert!(bottom(-1) < 0.8 * 122.0, "{}", bottom(-1));
    assert!(bottom(-8) < 122.0 && bottom(-8) > 0.9 * 122.0);
    assert!((bottom(-30) - 122.0).abs() < 1e-3);
    assert!((top(-30) - 122.0).abs() < 1e-3);
}

#[test]
fn opacity_fades_the_whole_output_to_the_backdrop() {
    let faded = GlassParams {
        opacity: 0.0,
        ..glass()
    };
    for pos in [[0.5, 0.5], [0.5, -79.5], [0.5, 83.5]] {
        let got = flat_composite(&faded, GREY, pos);
        assert!((got - GREY).abs() < 1e-6, "{pos:?}: {got}");
    }
}

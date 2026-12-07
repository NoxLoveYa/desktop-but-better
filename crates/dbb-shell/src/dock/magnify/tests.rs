use super::*;
use dbb_config::Dock;

fn params() -> Params {
    Params::new(
        &Dock {
            padding_px: 12,
            ..Dock::default()
        },
        96,
    )
}

fn mg(p: &Params) -> Magnify {
    Magnify::new(1.6, p.icon + p.gap)
}

fn icons(n: usize) -> Vec<Kind> {
    vec![Kind::Icon; n]
}

fn scales(p: &Params, k: &[Kind], dx: f32) -> Vec<f32> {
    let mut out = Vec::new();
    target_scales(p, k, &mg(p), dx, &mut out);
    out
}

#[test]
fn the_effects_map_the_animated_value_to_a_pose() {
    assert_eq!(
        pose(HoverEffect::Magnify, 1.4, 3.0),
        Pose {
            scale: 1.4,
            ..Pose::REST
        }
    );
    assert_eq!(
        pose(HoverEffect::Grow, 1.08, 3.0),
        Pose {
            visual: 1.08,
            ..Pose::REST
        }
    );
    assert_eq!(
        pose(HoverEffect::Lift, 2.0, 3.0),
        Pose {
            lift: 3.0,
            ..Pose::REST
        }
    );
    assert_eq!(pose(HoverEffect::None, 9.0, 3.0), Pose::REST);
    assert_eq!(target(HoverEffect::Grow, true, 1.5), 1.08);
    assert_eq!(target(HoverEffect::Grow, false, 1.5), 1.0);
    assert_eq!(target(HoverEffect::Lift, true, 1.5), 2.0);
    assert_eq!(target(HoverEffect::Magnify, false, 1.3), 1.3);
    assert_eq!(target(HoverEffect::None, true, 1.5), 1.0);
}

#[test]
fn a_cursor_in_the_middle_of_a_symmetric_dock_magnifies_symmetrically() {
    let p = params();
    let k = icons(7);
    let s = scales(&p, &k, 0.0);
    assert!(
        (s[3] - 1.6).abs() < 1e-3,
        "the middle icon gets the full amount"
    );
    for i in 0..3 {
        assert!(
            (s[i] - s[6 - i]).abs() < 1e-3,
            "symmetric falloff at {i}: {} vs {}",
            s[i],
            s[6 - i]
        );
    }
    assert!(
        s[3] > s[2] && s[2] > s[1] && s[1] >= s[0],
        "falls with the distance: {s:?}"
    );
}

#[test]
fn far_from_the_dock_nothing_grows() {
    let p = params();
    let k = icons(7);
    for dx in [-900.0, 900.0] {
        assert!(scales(&p, &k, dx).iter().all(|s| *s == 1.0));
    }
}

#[test]
fn the_icon_under_the_cursor_stays_under_it() {
    let p = params();
    let mut k = icons(3);
    k.push(Kind::Divider);
    k.extend(icons(4));
    let m = mg(&p);
    // Over the last icon: the glass grows on both sides, and the cursor must still be on that icon.
    let rest = layout::rest(&p, &k);
    for target in [0usize, 2, 4, 7] {
        let dx = rest.centre(target) - rest.total / 2.0;
        let mut sc = Vec::new();
        target_scales(&p, &k, &m, dx, &mut sc);
        let mut f = layout::Frame::default();
        let poses: Vec<Pose> = sc
            .iter()
            .map(|s| Pose {
                scale: *s,
                ..Pose::REST
            })
            .collect();
        layout::frame_into(&mut f, &p, &k, &poses, 0.0, 0.0);
        let (l, r) = f.cell[target];
        assert!(
            dx >= l && dx <= r,
            "icon {target}: cursor {dx} outside its cell {l}..{r}"
        );
        // And it is the biggest icon.
        assert!(
            sc.iter()
                .enumerate()
                .all(|(i, s)| i == target || *s <= sc[target] + 1e-3),
            "{sc:?}"
        );
    }
}

#[test]
fn the_scales_move_smoothly_with_the_cursor() {
    let p = params();
    let k = icons(7);
    let mut last = scales(&p, &k, -300.0);
    let mut dx = -300.0;
    while dx < 300.0 {
        dx += 0.5;
        let now = scales(&p, &k, dx);
        for (a, b) in last.iter().zip(&now) {
            assert!((a - b).abs() < 0.06, "jump of {} at {dx}", (a - b).abs());
        }
        last = now;
    }
}

#[test]
fn neighbours_never_overlap_while_magnified() {
    let p = params();
    let k = icons(7);
    let m = mg(&p);
    for dx in (-260..=260).step_by(13) {
        let mut sc = Vec::new();
        target_scales(&p, &k, &m, dx as f32, &mut sc);
        let mut s = Slots::default();
        s.fill_scales(&p, &k, &sc);
        for i in 1..k.len() {
            assert!(s.left[i - 1] + s.width[i - 1] + p.gap <= s.left[i] + 1e-3);
        }
    }
}

#[test]
fn the_widest_glass_is_the_most_any_cursor_position_gives() {
    let p = params();
    let k = icons(7);
    let m = mg(&p);
    let widest = max_width(&p, &k, &m);
    assert!(
        widest > 464.0 && widest < 464.0 + 7.0 * 56.0 * 0.6,
        "{widest}"
    );
    let mut s = Slots::default();
    for dx in (-300..=300).step_by(7) {
        let mut sc = Vec::new();
        target_scales(&p, &k, &m, dx as f32, &mut sc);
        s.fill_scales(&p, &k, &sc);
        assert!(s.total <= widest + 1e-3, "{} > {widest} at {dx}", s.total);
    }
    // Seven icons at 100 % and 1.6: 464 at rest, 548 at the widest (the cursor on the middle icon).
    assert!((widest - 548.0).abs() < 2.0, "widest = {widest}");
}

#[test]
fn a_narrow_monitor_lowers_the_magnification_until_it_fits() {
    let p = params();
    let k = icons(7);
    let full = limit_scale(&p, &k, 1.6, 10_000.0);
    assert_eq!(full, 1.6);
    let avail = 520.0;
    let s = limit_scale(&p, &k, 1.6, avail);
    assert!((1.1..1.6).contains(&s), "{s}");
    assert!(max_width(&p, &k, &Magnify::new(s, p.icon + p.gap)) <= avail + 1e-3);
    // No room even for the lowest setting: no magnification.
    assert_eq!(limit_scale(&p, &k, 1.6, 470.0), 1.0);
}

// --- the hover effect rides the slide of an auto-hiding dock (docs/visual-design.md 4) -----------------------------

use crate::anim::{ease_out, Curve};

/// The frame of seven icons with the cursor on the middle one, every icon's value `eased` by the reveal at slide value `hide`.
fn frame_at(hide: f32) -> layout::Frame {
    let p = params();
    let k = icons(7);
    let mut target = Vec::new();
    target_scales(&p, &k, &mg(&p), 0.0, &mut target);
    let strength = reveal_strength(hide);
    let poses: Vec<Pose> = target
        .iter()
        .map(|a| pose(HoverEffect::Magnify, eased(*a, strength), 0.0))
        .collect();
    let mut f = layout::Frame::default();
    layout::frame_into(&mut f, &p, &k, &poses, 400.0, 20.0);
    f
}

/// The slide value of the reveal at step `i` of `n`: the curve of the slide (ease out), 1 hidden to 0 shown.
fn slide_value(i: usize, n: usize) -> f32 {
    1.0 - Curve::EaseOut.at(i as f32 / n as f32)
}

#[test]
fn the_effect_is_off_when_hidden_and_whole_when_shown() {
    assert_eq!(reveal_strength(1.0), 0.0);
    assert_eq!(reveal_strength(0.0), 1.0);
    assert!((reveal_strength(0.25) - 0.75).abs() < 1e-6);
    // A value outside the slide's range or not a number never gives more or less than the ends.
    assert_eq!(reveal_strength(1.7), 0.0);
    assert_eq!(reveal_strength(-0.3), 1.0);
    assert_eq!(reveal_strength(f32::NAN), 1.0);
    for a in [0.8, 1.0, 1.35, 1.6, 1.72] {
        assert_eq!(eased(a, 0.0), AT_REST, "{a}");
        assert_eq!(eased(a, 1.0), a, "{a}: bit for bit at the end, no snap");
        assert_eq!(eased(a, 7.0), a);
        assert_eq!(eased(a, -1.0), AT_REST);
    }
    assert!((eased(1.6, 0.5) - 1.3).abs() < 1e-6);
}

#[test]
fn a_hidden_dock_is_at_rest_and_a_shown_one_is_fully_magnified() {
    let (rest, full) = (frame_at(1.0), frame_at(0.0));
    assert!(rest
        .rects
        .iter()
        .all(|r| (r.h - params().icon).abs() < 1e-4));
    assert!(full.glass.w > rest.glass.w);
    assert!(full.rects[3].h > rest.rects[3].h * 1.5);
    // The end of the slide is the whole effect: the frame is the one of a dock that never hid.
    let never_hid = {
        let p = params();
        let k = icons(7);
        let mut target = Vec::new();
        target_scales(&p, &k, &mg(&p), 0.0, &mut target);
        let poses: Vec<Pose> = target
            .iter()
            .map(|a| pose(HoverEffect::Magnify, *a, 0.0))
            .collect();
        let mut f = layout::Frame::default();
        layout::frame_into(&mut f, &p, &k, &poses, 400.0, 20.0);
        f
    };
    assert_eq!(full, never_hid, "no jump when the slide ends");
}

#[test]
fn the_effect_grows_with_the_slide_without_a_jump_at_either_end() {
    let n = 200;
    let frames: Vec<_> = (0..=n).map(|i| frame_at(slide_value(i, n))).collect();
    let (rest, full) = (&frames[0], &frames[n]);
    let span = full.glass.w - rest.glass.w;
    let rise = rest.rects[3].h;
    let mut last_w = rest.glass.w;
    for (i, f) in frames.iter().enumerate() {
        // Never backwards, never past the full effect.
        assert!(f.glass.w >= last_w - 1.0, "step {i}");
        assert!(f.glass.w <= full.glass.w + 1e-3, "step {i}");
        last_w = f.glass.w;
    }
    // The biggest step of the glass and of the middle icon is small next to the whole effect, first and last included:
    // nothing snaps in at the start and nothing is left to snap at the end.
    for pair in frames.windows(2) {
        let dw = (pair[1].glass.w - pair[0].glass.w).abs();
        let dh = (pair[1].rects[3].h - pair[0].rects[3].h).abs();
        assert!(dw <= span * 0.04, "glass jumps by {dw} of {span}");
        assert!(dh <= (full.rects[3].h - rise) * 0.04, "icon jumps by {dh}");
    }
    // The ends of the run are the ends of the effect, not a step short of them.
    assert_eq!(frames[0], frame_at(1.0));
    assert_eq!(frames[n], frame_at(0.0));
}

#[test]
fn hiding_plays_the_same_frames_backwards_so_nothing_resets() {
    let n = 100;
    // The hide runs the slide value 0 to 1 along the same curve. The frame is a function of that value alone: a value
    // the reveal passed gives the same frame on the way down (no state is kept, so nothing can reset or lag).
    let down: Vec<f32> = (0..=n)
        .map(|i| Curve::EaseOut.at(i as f32 / n as f32))
        .collect();
    let mut last = frame_at(down[0]).glass.w;
    for hide in &down {
        let w = frame_at(*hide).glass.w;
        assert!(
            w <= last + 1e-3,
            "the glass only gets narrower as the dock goes down"
        );
        assert_eq!(frame_at(*hide), frame_at(*hide), "a pure function");
        last = w;
    }
    // Hidden, nothing of the effect is left: the next reveal starts from rest.
    assert_eq!(frame_at(ease_out(1.0)), frame_at(1.0));
    assert!(frame_at(1.0)
        .rects
        .iter()
        .all(|r| r.h <= params().icon + 1e-4));
}

#[test]
fn the_effect_is_in_step_with_the_slide_not_with_the_cursor() {
    // Whatever the springs of the icons are doing, half way up is half of their value on the screen.
    for a in [1.2, 1.6, 1.9] {
        let half = eased(a, reveal_strength(0.5));
        assert!((half - (1.0 + (a - 1.0) * 0.5)).abs() < 1e-6);
    }
    // A hover effect other than magnification rides the same value: grow and lift go from rest as well.
    assert_eq!(pose(HoverEffect::Grow, eased(1.08, 0.0), 3.0), Pose::REST);
    assert_eq!(pose(HoverEffect::Lift, eased(2.0, 0.0), 3.0), Pose::REST);
    assert_eq!(pose(HoverEffect::Lift, eased(2.0, 1.0), 3.0).lift, 3.0);
}

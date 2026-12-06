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

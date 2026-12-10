mod special;

use super::*;

/// The original design numbers (padding 12); the shipped default padding is 18 since 2026-12-05.
fn params() -> Params {
    let dock = Dock {
        padding_px: 12,
        ..Dock::default()
    };
    Params::new(&dock, 96)
}

fn icons(n: usize) -> Vec<Kind> {
    vec![Kind::Icon; n]
}

#[test]
fn at_100_percent_the_params_are_the_design_numbers() {
    let p = params();
    assert_eq!((p.icon, p.gap, p.pad, p.glass_h), (56.0, 8.0, 12.0, 79.0));
    // Icon, 8 px, 3 px indicator are centred as one group in 79 px: 6 above, 6 below.
    assert_eq!(
        (p.icon_top, p.icon_bottom(), p.indicator_top()),
        (6.0, 62.0, 70.0)
    );
    assert_eq!(
        (p.divider_w, p.divider_h, p.indicator_w, p.indicator_w_fg),
        (1.0, 48.0, 18.0, 30.0)
    );
}

#[test]
fn seven_icons_rest_at_464_and_eight_slots_with_the_divider_at_473() {
    let p = params();
    assert_eq!(
        rest_width(&p, &icons(7)),
        2.0 * 12.0 + 7.0 * 56.0 + 6.0 * 8.0
    );
    assert_eq!(rest_width(&p, &icons(7)), 464.0);
    let mut k = icons(3);
    k.push(Kind::Divider);
    k.extend(icons(4));
    // 7 icons, one divider (1 px) and 7 gaps.
    assert_eq!(rest_width(&p, &k), 24.0 + 392.0 + 1.0 + 7.0 * 8.0);
    assert_eq!(rest_width(&p, &[]), 24.0);
}

#[test]
fn a_scaled_icon_widens_its_slot_and_pushes_the_rest_aside() {
    let p = params();
    let k = icons(3);
    let mut s = Slots::default();
    s.fill_scales(&p, &k, &[1.0, 1.5, 1.0]);
    assert_eq!(s.width, vec![56.0, 84.0, 56.0]);
    assert_eq!(s.left, vec![12.0, 76.0, 168.0]);
    assert_eq!(s.total, 12.0 + 56.0 + 8.0 + 84.0 + 8.0 + 56.0 + 12.0);
}

#[test]
fn the_glass_is_centred_keeps_its_height_and_icons_grow_upward() {
    let p = params();
    let k = icons(3);
    let mut f = Frame::default();
    frame_into(&mut f, &p, &k, &[Pose::REST; 3], 300.0, 100.0);
    let rest_bottom = f.rects[1].y + f.rects[1].h;
    assert_eq!(rest_bottom, 100.0 + 62.0);
    assert_eq!(f.glass.x + f.glass.w / 2.0, 300.0);
    let big = Pose {
        scale: 1.6,
        ..Pose::REST
    };
    let mut g = Frame::default();
    frame_into(&mut g, &p, &k, &[Pose::REST, big, Pose::REST], 300.0, 100.0);
    assert_eq!(g.glass.h, f.glass.h);
    assert_eq!(g.glass.y, f.glass.y);
    assert!(g.glass.w > f.glass.w);
    assert!(
        (g.glass.x + g.glass.w / 2.0 - 300.0).abs() <= 0.5,
        "stays centred"
    );
    let r = g.rects[1];
    assert_eq!(r.y + r.h, rest_bottom, "the bottom edge stays");
    assert!((r.h - 56.0 * 1.6).abs() < 1e-3 && r.y < f.rects[1].y);
}

#[test]
fn the_glass_edges_are_whole_pixels() {
    let p = params();
    let mut f = Frame::default();
    frame_into(
        &mut f,
        &p,
        &icons(4),
        &[Pose {
            scale: 1.37,
            ..Pose::REST
        }; 4],
        301.3,
        10.0,
    );
    assert_eq!(f.glass.x.fract(), 0.0);
    assert_eq!(f.glass.w.fract(), 0.0);
}

#[test]
fn slots_never_overlap() {
    let p = params();
    let mut k = icons(3);
    k.push(Kind::Divider);
    k.extend(icons(3));
    let poses: Vec<Pose> = (0..k.len())
        .map(|i| Pose {
            scale: 1.0 + 0.1 * i as f32,
            ..Pose::REST
        })
        .collect();
    let mut f = Frame::default();
    frame_into(&mut f, &p, &k, &poses, 400.0, 0.0);
    for i in 1..k.len() {
        assert!(f.slots.left[i - 1] + f.slots.width[i - 1] + p.gap <= f.slots.left[i] + 1e-3);
    }
    for c in f.cell.windows(2) {
        assert!(c[0].1 <= c[1].0 + 1e-3, "click cells do not overlap");
    }
}

#[test]
fn the_divider_is_a_one_pixel_line_centred_in_the_glass() {
    let p = params();
    let k = [Kind::Icon, Kind::Divider, Kind::Icon];
    let mut f = Frame::default();
    frame_into(&mut f, &p, &k, &[Pose::REST; 3], 200.0, 50.0);
    let d = f.rects[1];
    assert_eq!((d.w, d.h), (1.0, 48.0));
    assert_eq!(d.y, 50.0 + (79.0 - 48.0) / 2.0);
}

#[test]
fn lift_and_visual_scale_move_the_icon_not_its_neighbours() {
    let p = params();
    let k = icons(3);
    let mut a = Frame::default();
    frame_into(&mut a, &p, &k, &[Pose::REST; 3], 200.0, 0.0);
    let mut b = Frame::default();
    let posed = Pose {
        scale: 1.0,
        lift: 3.0,
        visual: 1.08,
        dx: 0.0,
    };
    frame_into(&mut b, &p, &k, &[Pose::REST, posed, Pose::REST], 200.0, 0.0);
    assert_eq!(a.glass, b.glass);
    assert_eq!(a.rects[0], b.rects[0]);
    assert_eq!(a.rects[2], b.rects[2]);
    let (r0, r1) = (a.rects[1], b.rects[1]);
    assert!((r1.w - 56.0 * 1.08).abs() < 1e-3);
    assert!(
        ((r1.x + r1.w / 2.0) - (r0.x + r0.w / 2.0)).abs() < 1e-3,
        "centred on the slot"
    );
    assert!(r1.y + r1.h < r0.y + r0.h, "rises");
}

#[test]
fn dx_slides_one_slot_without_touching_the_glass_or_the_neighbours() {
    let p = params();
    let k = [Kind::Icon, Kind::Icon, Kind::Divider, Kind::Icon];
    let mut a = Frame::default();
    frame_into(&mut a, &p, &k, &[Pose::REST; 4], 300.0, 0.0);
    let mut b = Frame::default();
    let slid = Pose {
        dx: 20.0,
        ..Pose::REST
    };
    frame_into(
        &mut b,
        &p,
        &k,
        &[Pose::REST, slid, slid, Pose::REST],
        300.0,
        0.0,
    );
    assert_eq!(a.glass, b.glass);
    assert_eq!((a.rects[0], a.rects[3]), (b.rects[0], b.rects[3]));
    assert_eq!(b.rects[1].x, a.rects[1].x + 20.0);
    assert_eq!(
        b.cell[1].0,
        a.cell[1].0 + 20.0,
        "the click cell follows the icon"
    );
    assert_eq!(
        b.slots.left[1],
        a.slots.left[1] + 20.0,
        "so does the indicator's slot"
    );
    assert_eq!(b.rects[2], a.rects[2], "a divider never slides");
}

#[test]
fn a_narrow_monitor_shrinks_the_icons_and_stops_at_the_floor() {
    let p = params();
    let k = icons(10);
    let wide = rest_width(&p, &k);
    assert_eq!(fit(&p, &k, wide + 5.0), p);
    let f = fit(&p, &k, 500.0);
    assert!(f.icon < 56.0 && rest_width(&f, &k) <= 500.0);
    assert!(rest_width(&f, &k) > 500.0 - 10.0, "uses the room");
    assert_eq!(fit(&p, &k, 10.0).icon, MIN_ICON);
    // The icon group is re-centred for the smaller icon.
    assert!(f.icon_top > p.icon_top);
}

#[test]
fn the_scale_follows_the_monitor() {
    let p = Params::new(
        &Dock {
            padding_px: 12,
            ..Dock::default()
        },
        144,
    );
    assert_eq!((p.icon, p.gap, p.pad, p.glass_h), (84.0, 12.0, 18.0, 119.0));
    // 118.5 rounds to 119
}

#[test]
fn hover_bounds_hold_the_glass_and_the_icons_that_rise_over_it() {
    let p = params();
    let k = icons(3);
    let mut f = Frame::default();
    frame_into(
        &mut f,
        &p,
        &k,
        &[
            Pose::REST,
            Pose {
                scale: 2.0,
                ..Pose::REST
            },
            Pose::REST,
        ],
        300.0,
        100.0,
    );
    let (l, t, r, b) = hover_bounds(&f);
    assert!(t < 100, "the 112 px icon rises over the 79 px glass");
    assert_eq!(b, 179);
    assert!(l <= f.glass.x as i32 && r >= (f.glass.x + f.glass.w) as i32);
}

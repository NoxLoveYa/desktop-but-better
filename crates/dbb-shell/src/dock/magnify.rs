//! Hover effects of the dock (pure, docs/visual-design.md 1): per-icon target values for magnification, lift, grow and
//! none, and the geometry that magnification needs.
//!
//! One number per icon is animated (`a`, a spring in the UI): [`pose`] turns it into a [`Pose`] for the effect.
//! Magnification: `a` is the icon's scale. Grow: `a` runs 1 to `1 + GROW` and scales the icon without moving its
//! neighbours. Lift: `a` runs 1 to 2 and `a - 1` is the fraction of the lift.
//!
//! # Magnification keeps the icon under the cursor
//!
//! `anim::Magnify` gives a scale from the distance between the cursor and an icon's **rest** centre. The glass is
//! centred and grows on both sides, so an icon's magnified position is not its rest position: with the cursor at its
//! rest centre the icon would slide away from it. [`target_scales`] therefore looks for the rest-space point `u` whose
//! magnified position is the cursor (bisection: the position of `u` is continuous in `u`, and it can differ from `u`
//! by at most half the total growth), and takes the scales for a cursor at `u`.

use dbb_config::HoverEffect;

use super::layout::{self, Kind, Params, Pose, Slots, GROW};
use crate::anim::{Magnify, MIN_MAGNIFICATION};

/// The resting value of `a`.
pub const AT_REST: f32 = 1.0;

/// `a` for an icon: `hovered` is the icon under the cursor; `magnified` is its scale from [`target_scales`]
/// (used by the magnify effect only).
pub fn target(effect: HoverEffect, hovered: bool, magnified: f32) -> f32 {
    match effect {
        HoverEffect::Magnify => magnified,
        HoverEffect::Grow if hovered => 1.0 + GROW,
        HoverEffect::Lift if hovered => 2.0,
        _ => AT_REST,
    }
}

/// The pose for the animated value `a`.
pub fn pose(effect: HoverEffect, a: f32, lift_px: f32) -> Pose {
    match effect {
        HoverEffect::Magnify => Pose {
            scale: a,
            ..Pose::REST
        },
        HoverEffect::Grow => Pose {
            visual: a,
            ..Pose::REST
        },
        HoverEffect::Lift => Pose {
            lift: (a - 1.0) * lift_px,
            ..Pose::REST
        },
        HoverEffect::None => Pose::REST,
    }
}

/// Rest centres of the slots, from the centre of the glass at rest.
fn rest_centres(p: &Params, kinds: &[Kind]) -> Vec<f32> {
    let r = layout::rest(p, kinds);
    (0..kinds.len())
        .map(|i| r.centre(i) - r.total / 2.0)
        .collect()
}

fn scales_for(mg: &Magnify, kinds: &[Kind], centres: &[f32], u: f32, out: &mut Vec<f32>) {
    out.clear();
    out.extend(kinds.iter().zip(centres).map(|(k, c)| {
        if *k == Kind::Icon {
            mg.scale(u - c)
        } else {
            1.0
        }
    }));
}

/// Where the rest-space point `u` (from the glass centre) is when the scales are `scales`: between two slot centres it
/// moves linearly with them, past the ends with the end slot's scale.
fn position_of(u: f32, centres: &[f32], scales: &[f32], slots: &Slots) -> f32 {
    let n = centres.len();
    if n == 0 {
        return u;
    }
    let m = |i: usize| slots.centre(i) - slots.total / 2.0;
    if u <= centres[0] {
        return m(0) - (centres[0] - u) * scales[0];
    }
    if u >= centres[n - 1] {
        return m(n - 1) + (u - centres[n - 1]) * scales[n - 1];
    }
    let i = centres.partition_point(|c| *c <= u).clamp(1, n - 1);
    let t = (u - centres[i - 1]) / (centres[i] - centres[i - 1]);
    m(i - 1) + (m(i) - m(i - 1)) * t
}

/// The magnification scale of every slot for a cursor `dx` right of the glass centre (dividers: 1), such that the
/// part of the dock under the cursor stays under it.
pub fn target_scales(p: &Params, kinds: &[Kind], mg: &Magnify, dx: f32, out: &mut Vec<f32>) {
    let centres = rest_centres(p, kinds);
    let mut slots = Slots::default();
    let mut scales = Vec::with_capacity(kinds.len());
    // At most half the growth of the whole dock separates a point's rest and magnified positions.
    let widest = {
        scales.extend(
            kinds
                .iter()
                .map(|k| if *k == Kind::Icon { mg.max_scale } else { 1.0 }),
        );
        slots.fill_scales(p, kinds, &scales);
        slots.total
    };
    let slack = (widest - layout::rest_width(p, kinds)) / 2.0 + 1.0;
    let at = |u: f32, scales: &mut Vec<f32>, slots: &mut Slots| {
        scales_for(mg, kinds, &centres, u, scales);
        slots.fill_scales(p, kinds, scales);
        position_of(u, &centres, scales, slots)
    };
    let (mut lo, mut hi) = (dx - slack, dx + slack);
    let u = if at(lo, &mut scales, &mut slots) <= dx && at(hi, &mut scales, &mut slots) >= dx {
        for _ in 0..24 {
            let mid = (lo + hi) / 2.0;
            if at(mid, &mut scales, &mut slots) < dx {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        (lo + hi) / 2.0
    } else {
        dx
    };
    scales_for(mg, kinds, &centres, u, out);
}

/// The widest the glass gets for any cursor position, with `mg`.
pub fn max_width(p: &Params, kinds: &[Kind], mg: &Magnify) -> f32 {
    let centres = rest_centres(p, kinds);
    let (Some(first), Some(last)) = (centres.first(), centres.last()) else {
        return layout::rest_width(p, kinds);
    };
    let step = (p.icon / 8.0).max(1.0);
    let (mut u, end) = (first - mg.radius, last + mg.radius);
    let (mut scales, mut slots) = (Vec::with_capacity(kinds.len()), Slots::default());
    let mut widest = layout::rest_width(p, kinds);
    while u <= end {
        scales_for(mg, kinds, &centres, u, &mut scales);
        slots.fill_scales(p, kinds, &scales);
        widest = widest.max(slots.total);
        u += step;
    }
    widest
}

/// The largest magnification (at most `wanted`) whose widest glass fits `avail`; below the lowest the setting allows
/// there is none: `1.0`.
pub fn limit_scale(p: &Params, kinds: &[Kind], wanted: f32, avail: f32) -> f32 {
    let pitch = p.icon + p.gap;
    let wide = |s: f32| max_width(p, kinds, &Magnify::new(s, pitch));
    if wide(wanted) <= avail {
        return wanted;
    }
    if wide(MIN_MAGNIFICATION) > avail {
        return 1.0;
    }
    let (mut lo, mut hi) = (MIN_MAGNIFICATION, wanted);
    for _ in 0..12 {
        let mid = (lo + hi) / 2.0;
        if wide(mid) <= avail {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    lo
}

#[cfg(test)]
mod tests {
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
}

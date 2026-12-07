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

/// How much of the hover effect an auto-hiding dock shows while it slides (docs/visual-design.md 4): the value `hide` of
/// its slide (`autohide::HIDDEN` = 1 down below the edge, `SHOWN` = 0 up) turned around: 0 hidden, 1 shown. The slide
/// and the effect run on the one value, so they cannot drift apart; the ends are exact.
pub fn reveal_strength(hide: f32) -> f32 {
    if hide.is_finite() {
        (1.0 - hide).clamp(0.0, 1.0)
    } else {
        1.0
    }
}

/// The animated value `a` of an icon as the dock shows it at `strength` ([`reveal_strength`]): [`AT_REST`] at 0, `a` at 1,
/// in a straight line between. What the spring of an icon does is kept whole (its velocity is never touched), only what
/// of it is on the screen is scaled.
pub fn eased(a: f32, strength: f32) -> f32 {
    AT_REST + (a - AT_REST) * strength.clamp(0.0, 1.0)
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
    let wide = |s: f32| max_width(p, kinds, &Magnify::with_spread(s, pitch, p.spread));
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
mod tests;

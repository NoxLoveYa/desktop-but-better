//! Dock layout (pure, docs/shell-design.md 6.1, docs/visual-design.md 1, 12a): slots left to right (icons and one
//! divider), their rectangles at rest and when scaled, and the glass around them.
//!
//! Everything is `f32` device pixels. A slot is an icon (`icon * scale` wide) or the divider (1 px, 48 px tall);
//! slots are `gap` apart and the glass adds `pad` on both sides. The glass is centred on `centre_x`, its height
//! never changes, and an icon grows **upward**: its bottom edge stays where it is at rest.
//!
//! Nothing here reads a clock or a window. The per-frame path (`Slots::fill_with`, `frame_into`) reuses the vectors
//! it is given.

use dbb_config::Dock;
use dbb_glass::RectF;

use crate::bar::scale;

/// Divider between pinned and running apps: 1 px wide, 48 px tall (visual-design 1).
pub const DIVIDER_W: i32 = 1;
pub const DIVIDER_H: i32 = 48;
/// Running indicator (shell-design 12a): 18 × 3 px, 8 px below the icon; 30 px wide for the foreground app.
pub const INDICATOR_GAP: i32 = 8;
pub const INDICATOR_H: i32 = 3;
pub const INDICATOR_W: i32 = 18;
pub const INDICATOR_W_FG: i32 = 30;
/// Room above the highest icon for the name label (text height plus the gap to the icon).
pub const LABEL_ZONE: i32 = 26;
/// `lift` hover effect: the icon rises by this much (visual-design 1).
pub const LIFT_PX: i32 = 3;
/// `grow` hover effect: the hovered icon is 8 % bigger.
pub const GROW: f32 = 0.08;
/// Height of the launch bounce as a fraction of the icon size.
pub const BOUNCE_FRACTION: f32 = 0.4;
/// Icons are never fitted smaller than this (device pixels).
pub const MIN_ICON: f32 = 24.0;

/// What a slot holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Icon,
    Divider,
}

/// Sizes of the dock at one scale, device pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Params {
    pub icon: f32,
    pub gap: f32,
    pub pad: f32,
    pub glass_h: f32,
    /// Top of the icon at rest, from the top of the glass: icon, indicator gap and indicator are centred as a group.
    pub icon_top: f32,
    pub divider_w: f32,
    pub divider_h: f32,
    pub indicator_gap: f32,
    pub indicator_h: f32,
    pub indicator_w: f32,
    pub indicator_w_fg: f32,
    pub lift: f32,
    pub label_zone: f32,
}

impl Params {
    /// The dock settings at `dpi` (96 = 100 %), every part scaled and rounded on its own like `dock::metrics`.
    pub fn new(d: &Dock, dpi: u32) -> Self {
        let s = |px: i32| scale(px, dpi) as f32;
        let glass_h = s(d.height_px as i32);
        let p = Self {
            icon: 0.0,
            gap: s(d.gap_px as i32),
            pad: s(d.padding_px as i32),
            glass_h,
            icon_top: 0.0,
            divider_w: s(DIVIDER_W).max(1.0),
            divider_h: s(DIVIDER_H).min(glass_h),
            indicator_gap: s(INDICATOR_GAP),
            indicator_h: s(INDICATOR_H).max(2.0),
            indicator_w: s(INDICATOR_W),
            indicator_w_fg: s(INDICATOR_W_FG),
            lift: s(LIFT_PX),
            label_zone: s(LABEL_ZONE),
        };
        p.with_icon(s(d.icon_px as i32))
    }

    /// The same sizes with another icon size (the fit to a narrow monitor); `icon_top` follows.
    pub fn with_icon(mut self, icon: f32) -> Self {
        self.icon = icon;
        let group = icon + self.indicator_gap + self.indicator_h;
        self.icon_top = ((self.glass_h - group) / 2.0).floor().max(0.0);
        self
    }

    /// Bottom of the icon at rest (and of every magnified icon), from the top of the glass.
    pub fn icon_bottom(&self) -> f32 {
        self.icon_top + self.icon
    }

    /// Top of the running indicator, from the top of the glass.
    pub fn indicator_top(&self) -> f32 {
        self.icon_bottom() + self.indicator_gap
    }

    /// How high a bounce lifts the icon.
    pub fn bounce(&self) -> f32 {
        (self.icon * BOUNCE_FRACTION).round()
    }
}

/// Where the slots lie, x from the left edge of the glass (or from the window when [`Frame`] made them).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Slots {
    pub left: Vec<f32>,
    pub width: Vec<f32>,
    /// Width of the glass: both paddings and every slot and gap.
    pub total: f32,
}

impl Slots {
    /// Slot `i` is `scale(i)` times its rest width; dividers never scale.
    pub fn fill_with(&mut self, p: &Params, kinds: &[Kind], scale: impl Fn(usize) -> f32) {
        self.left.clear();
        self.width.clear();
        let mut x = p.pad;
        for (i, k) in kinds.iter().enumerate() {
            let w = match k {
                Kind::Icon => p.icon * scale(i).max(0.0),
                Kind::Divider => p.divider_w,
            };
            self.left.push(x);
            self.width.push(w);
            x += w + p.gap;
        }
        self.total = if kinds.is_empty() {
            2.0 * p.pad
        } else {
            x - p.gap + p.pad
        };
    }

    pub fn fill_scales(&mut self, p: &Params, kinds: &[Kind], scales: &[f32]) {
        self.fill_with(p, kinds, |i| scales.get(i).copied().unwrap_or(1.0));
    }

    pub fn centre(&self, i: usize) -> f32 {
        self.left[i] + self.width[i] / 2.0
    }
}

/// The slots at rest.
pub fn rest(p: &Params, kinds: &[Kind]) -> Slots {
    let mut s = Slots::default();
    s.fill_with(p, kinds, |_| 1.0);
    s
}

/// Width of the glass at rest.
pub fn rest_width(p: &Params, kinds: &[Kind]) -> f32 {
    rest(p, kinds).total
}

/// Shrinks the icons until the glass at rest is at most `avail` wide (a monitor too narrow for the apps), never
/// below [`MIN_ICON`].
pub fn fit(p: &Params, kinds: &[Kind], avail: f32) -> Params {
    if rest_width(p, kinds) <= avail {
        return *p;
    }
    let icons = kinds.iter().filter(|k| **k == Kind::Icon).count() as f32;
    if icons == 0.0 {
        return *p;
    }
    let fixed = rest_width(&p.with_icon(0.0), kinds);
    let icon = ((avail - fixed) / icons)
        .floor()
        .clamp(MIN_ICON.min(p.icon), p.icon);
    p.with_icon(icon)
}

/// What an icon is and does in one frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    /// Layout scale (magnification): the slot is this much wider and the icon this much taller.
    pub scale: f32,
    /// Extra rise in pixels (lift effect, launch bounce).
    pub lift: f32,
    /// Scale about the icon's centre that does not move the neighbours (grow effect, press).
    pub visual: f32,
    /// Slides the whole slot (icon, click cell, indicator) sideways without moving its neighbours or changing the
    /// glass (reordering pinned icons). Dividers ignore it.
    pub dx: f32,
}

impl Pose {
    pub const REST: Pose = Pose {
        scale: 1.0,
        lift: 0.0,
        visual: 1.0,
        dx: 0.0,
    };
}

/// One computed frame of the dock, in window pixels.
#[derive(Clone, Debug, PartialEq)]
pub struct Frame {
    /// The glass: whole pixel edges, so the sprite and the overlay agree (glass_window docs).
    pub glass: RectF,
    /// Per slot: the icon rectangle after scale, lift and visual scale; the divider's rectangle for a divider.
    pub rects: Vec<RectF>,
    /// Per slot: the cell (x range) a click belongs to, in window x; the slot widened by half a gap each side.
    pub cell: Vec<(f32, f32)>,
    /// Slots in window x (`left`, `width`), before the visual scale.
    pub slots: Slots,
}

impl Default for Frame {
    fn default() -> Self {
        Self {
            glass: RectF {
                x: 0.0,
                y: 0.0,
                w: 0.0,
                h: 0.0,
            },
            rects: Vec::new(),
            cell: Vec::new(),
            slots: Slots::default(),
        }
    }
}

/// The frame for `poses` (one per slot): the glass centred on window x `centre_x` with its top at `glass_top`.
pub fn frame_into(
    out: &mut Frame,
    p: &Params,
    kinds: &[Kind],
    poses: &[Pose],
    centre_x: f32,
    glass_top: f32,
) {
    let pose = |i: usize| poses.get(i).copied().unwrap_or(Pose::REST);
    out.slots.fill_with(p, kinds, |i| pose(i).scale);
    let total = out.slots.total;
    let origin = centre_x - total / 2.0;
    let (left, right) = (origin.round(), (centre_x + total / 2.0).round());
    out.glass = RectF {
        x: left,
        y: glass_top,
        w: right - left,
        h: p.glass_h,
    };
    out.rects.clear();
    out.cell.clear();
    let bottom = glass_top + p.icon_bottom();
    for (i, k) in kinds.iter().enumerate() {
        out.slots.left[i] += origin + if *k == Kind::Icon { pose(i).dx } else { 0.0 };
        let (x, w) = (out.slots.left[i], out.slots.width[i]);
        out.cell.push((x - p.gap / 2.0, x + w + p.gap / 2.0));
        out.rects.push(match k {
            Kind::Divider => RectF {
                x,
                y: glass_top + (p.glass_h - p.divider_h) / 2.0,
                w,
                h: p.divider_h,
            },
            Kind::Icon => {
                let po = pose(i);
                let h = p.icon * po.scale;
                let r = RectF {
                    x,
                    y: bottom - h - po.lift,
                    w,
                    h,
                };
                shrink(r, po.visual)
            }
        });
    }
}

/// `r` scaled about its centre.
pub fn shrink(r: RectF, s: f32) -> RectF {
    let (w, h) = (r.w * s, r.h * s);
    RectF {
        x: r.x + (r.w - w) / 2.0,
        y: r.y + (r.h - h) / 2.0,
        w,
        h,
    }
}

/// The smallest rectangle (window pixels, whole pixels) that holds the glass and every icon of `frame`: the part of
/// the window that takes input while the dock is hovered.
pub fn hover_bounds(frame: &Frame) -> (i32, i32, i32, i32) {
    let g = frame.glass;
    let (mut l, mut t, mut r, mut b) = (g.x, g.y, g.x + g.w, g.y + g.h);
    for q in &frame.rects {
        l = l.min(q.x);
        t = t.min(q.y);
        r = r.max(q.x + q.w);
        b = b.max(q.y + q.h);
    }
    (
        l.floor() as i32,
        t.floor() as i32,
        r.ceil() as i32,
        b.ceil() as i32,
    )
}

#[cfg(test)]
mod tests {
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
}

//! The look of a glass window as pure numbers: what the sprites and the overlay are made from, and how an overlay
//! glass is fitted into the room the window leaves around a piece. No windows, no GPU: everything here is unit-tested.
//!
//! Option B (docs/shell-design.md 5.2): DWM paints the blurred, veiled body (`dbb_win::comp::GlassLook`, from the same
//! `GlassParams`), and the wgpu overlay adds what does not depend on the backdrop: hairlines, dark line, film. The two
//! must come from one `GlassParams` per piece, so the overlay's `b0` matches the sprite's body.

use dbb_glass::{GlassParams, RectF};
use dbb_win::comp::GlassLook;

/// How the sprites are painted.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Paint {
    /// The host backdrop through the effect graph (the glass).
    Glass,
    /// "Transparency effects" off: an opaque colour, the veil over a typical grey (`GlassLook::fallback`).
    Tint,
    /// High contrast: an opaque system colour (straight RGB), a plain edge, no film.
    HighContrast([f32; 3]),
}

/// Everything the look depends on except the size of a piece and the monitor scale.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    /// `glass.appearance`, 0 clear .. 1 frosted.
    pub appearance: f32,
    /// Veil colour, 0 dark .. 1 light (already resolved from `glass.scheme` and the Windows theme).
    pub scheme: f32,
    /// `glass.opacity`.
    pub opacity: f32,
    /// `glass.edge_dark`.
    pub edge_dark: f32,
    pub paint: Paint,
    /// `glass.scheme` is `auto`: in refraction the scheme follows the luma of the backdrop under the glass instead of
    /// the Windows theme (`dbb_glass::scheme`), and `scheme` above then holds the value in use.
    pub scheme_auto: bool,
}

impl Default for Look {
    fn default() -> Self {
        Self {
            appearance: 0.5,
            scheme: 1.0,
            opacity: 1.0,
            edge_dark: 0.5,
            paint: Paint::Glass,
            scheme_auto: false,
        }
    }
}

/// The shader's own shadow strength, and the factor the light scheme gets (docs/liquid-glass-look.md, "Shadow light
/// cut": the overlay cannot see the backdrop, so one strength per scheme) [U: taste].
const SHADOW_DARK: f32 = 0.05;
const SHADOW_LIGHT: f32 = 0.05 * 0.65;
/// Hairline floor of the DPI rule (liquid-glass-look.md 9): a 1 px line at reduced strength.
const HAIRLINE_FLOOR_PX: f32 = 0.7;

/// The pixel-aligned shape of a piece: the overlay glass is placed by an integer centre and an integer size.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Snapped {
    pub left: i32,
    pub top: i32,
    pub w: i32,
    pub h: i32,
}

impl Snapped {
    pub fn of(r: RectF) -> Self {
        let f = |v: f32| if v.is_finite() { v.round() as i32 } else { 0 };
        Self {
            left: f(r.x),
            top: f(r.y),
            w: f(r.w).max(0),
            h: f(r.h).max(0),
        }
    }

    /// The integer centre `GlassItem` is placed by. The glass edges then fall on `left` and `left + w` exactly for
    /// even and odd sizes alike (the draw rect starts `draw_w / 2` left of the centre, rounded down).
    pub fn centre(&self) -> [i32; 2] {
        [self.left + self.w / 2, self.top + self.h / 2]
    }

    /// Smallest distance from the piece to an edge of a `window` sized canvas; negative when it sticks out.
    pub fn room(&self, window: [u32; 2]) -> i32 {
        let (w, h) = (window[0] as i32, window[1] as i32);
        self.left
            .min(self.top)
            .min(w - (self.left + self.w))
            .min(h - (self.top + self.h))
    }
}

/// The glass parameters of one piece before the overlay flag and the fit: size, radius, scheme, Appearance and the
/// DPI rule for hairlines. The sprite's `GlassLook` is made from these.
pub fn base_params(look: &Look, size: [f32; 2], radius: f32, dpi: u32) -> GlassParams {
    let d = GlassParams::default();
    // Hairlines are measured in device px at 2x; the product scales them by `monitor_scale / 2`, floor 0.7 px.
    let hair = (dpi.max(1) as f32 / 96.0) / 2.0;
    let scheme = look.scheme.clamp(0.0, 1.0);
    let high_contrast = matches!(look.paint, Paint::HighContrast(_));
    GlassParams {
        size_px: size,
        corner_radius_px: radius,
        margin_px: 0,
        opacity: look.opacity,
        appearance: look.appearance,
        scheme,
        edge_dark: if high_contrast { 1.0 } else { look.edge_dark },
        rim_width_px: (d.rim_width_px * hair).max(HAIRLINE_FLOOR_PX),
        dark_width_px: (d.dark_width_px * hair).max(HAIRLINE_FLOOR_PX),
        dark_offset_px: d.dark_offset_px * hair,
        shadow_opacity: if high_contrast {
            0.0
        } else {
            SHADOW_DARK + (SHADOW_LIGHT - SHADOW_DARK) * scheme
        },
        // A plain edge in high contrast: no light, no glow.
        rim_peak: if high_contrast { 0.0 } else { d.rim_peak },
        glow_top: if high_contrast { 0.0 } else { d.glow_top },
        glow_bottom: if high_contrast { 0.0 } else { d.glow_bottom },
        ..d
    }
}

/// The overlay glass of a piece, fitted into `room` px around it, or `None` when it cannot be drawn there (no area, or
/// less than the 2 px the dark line needs). The scene refuses a glass whose draw rect (the glass plus its margin on
/// every side) leaves the canvas, and the window only has a thin film around a piece (the dock has 6 px below its
/// glass, the top bar 4), so the shadow gives way first: its reach shrinks to the room, then it goes, then the dark
/// line.
pub fn overlay_params(
    look: &Look,
    size: [f32; 2],
    radius: f32,
    dpi: u32,
    room: i32,
) -> Option<GlassParams> {
    fit_params(
        GlassParams {
            overlay: true,
            ..base_params(look, size, radius, dpi)
        },
        room,
    )
}

/// The full glass of a piece (refraction): [`base_params`] fitted into `room` px the same way as the overlay. The room is
/// the distance to the edge of the backdrop texture, which the window grows by the blur reach, so the glass almost always
/// fits whole.
pub fn glass_params(
    look: &Look,
    size: [f32; 2],
    radius: f32,
    dpi: u32,
    room: i32,
) -> Option<GlassParams> {
    fit_params(base_params(look, size, radius, dpi), room)
}

/// `p` as a flat panel: the body of the glass (blur, veil, opacity) and nothing at its edge: no rim, no glow, no dark
/// line, no shadow, no lens bending and no colour spread. The margin then is the 2 px minimum, so the panel may sit
/// anywhere in a window whose canvas reaches 2 px past it.
pub fn flatten(p: GlassParams) -> GlassParams {
    GlassParams {
        rim_peak: 0.0,
        glow_top: 0.0,
        glow_bottom: 0.0,
        edge_dark: 0.0,
        shadow_opacity: 0.0,
        lens_disp_rel: 0.0,
        lens_height_px: 0.0,
        chroma_max: 0.0,
        dispersion: 0.0,
        spill: 0.0,
        ..p
    }
}

/// [`glass_params`] of a flat panel (see [`flatten`]), refraction only: in option B a flat panel has no overlay at all.
pub fn flat_glass_params(
    look: &Look,
    size: [f32; 2],
    radius: f32,
    dpi: u32,
    room: i32,
) -> Option<GlassParams> {
    fit_params(flatten(base_params(look, size, radius, dpi)), room)
}

/// `p` degraded until its draw rect fits `room` (see [`overlay_params`]).
fn fit_params(mut p: GlassParams, room: i32) -> Option<GlassParams> {
    let size = p.size_px;
    if !(size[0] >= 1.0 && size[1] >= 1.0) {
        return None;
    }
    let fits = |p: &GlassParams| i64::from(p.resolve().margin) <= i64::from(room);
    if fits(&p) {
        return Some(p);
    }
    if p.shadow_opacity > 0.0 {
        let min_side = size[0].min(size[1]);
        let reach = (p.shadow_radius_rel.max(0.0) + p.shadow_offset_rel.abs()) * min_side;
        if reach > 0.0 && room >= 1 {
            // `reach` just under `room` resolves to a margin of `room` (ceil).
            let k = (room as f32 - 0.5) / reach;
            p.shadow_radius_rel *= k;
            p.shadow_offset_rel *= k;
            if fits(&p) {
                return Some(p);
            }
        }
        p.shadow_opacity = 0.0;
        if fits(&p) {
            return Some(p);
        }
    }
    p.edge_dark = 0.0;
    fits(&p).then_some(p)
}

/// The sprite's look for a piece. In `Tint` and `HighContrast` the sprite is a fully opaque colour: with any
/// transparency the sharp desktop shows through (comp docs), so its opacity is 1 whatever `glass.opacity` says.
pub fn sprite_look(look: &Look, size: [f32; 2], radius: f32, dpi: u32) -> GlassLook {
    let mut g = GlassLook::from_params(&base_params(look, size, radius, dpi));
    match look.paint {
        Paint::Glass => {}
        Paint::Tint => g.opacity = 1.0,
        Paint::HighContrast([r, gr, b]) => {
            g.opacity = 1.0;
            g.fallback = [r, gr, b, 1.0];
        }
    }
    g
}

#[cfg(test)]
mod tests {
    use super::*;

    fn look() -> Look {
        Look::default()
    }

    fn draw_rect(p: &GlassParams, s: Snapped) -> dbb_glass::Rect {
        dbb_glass::GlassItem {
            centre: s.centre(),
            params: p.clone(),
        }
        .draw_rect()
    }

    fn inside(r: dbb_glass::Rect, window: [u32; 2]) -> bool {
        r.x >= 0
            && r.y >= 0
            && r.x + r.w as i32 <= window[0] as i32
            && r.y + r.h as i32 <= window[1] as i32
    }

    #[test]
    fn snapping_keeps_the_glass_edges_on_the_piece_for_even_and_odd_sizes() {
        for (w, h) in [(220, 32), (221, 32), (180, 33), (181, 31)] {
            let s = Snapped {
                left: 7,
                top: 5,
                w,
                h,
            };
            let p = overlay_params(&look(), [w as f32, h as f32], 16.0, 96, 4).expect("fits");
            let r = draw_rect(&p, s);
            let m = p.resolve().margin as i32;
            assert_eq!((r.x + m, r.y + m), (s.left, s.top), "{w}x{h}");
            assert_eq!((r.w as i32 - 2 * m, r.h as i32 - 2 * m), (w, h), "{w}x{h}");
        }
    }

    #[test]
    fn snapping_rounds_a_fractional_rect_to_whole_pixels() {
        let s = Snapped::of(RectF {
            x: 5.6,
            y: 4.4,
            w: 100.4,
            h: 31.6,
        });
        assert_eq!(
            s,
            Snapped {
                left: 6,
                top: 4,
                w: 100,
                h: 32
            }
        );
        assert_eq!(
            Snapped::of(RectF {
                x: f32::NAN,
                y: 0.0,
                w: -3.0,
                h: 2.0
            }),
            Snapped {
                left: 0,
                top: 0,
                w: 0,
                h: 2
            }
        );
    }

    #[test]
    fn room_is_the_smallest_distance_to_a_window_edge() {
        let s = Snapped {
            left: 6,
            top: 5,
            w: 100,
            h: 32,
        };
        assert_eq!(s.room([112, 41]), 4); // 41 - 37 below, 6 left, 6 right, 5 above
        assert_eq!(s.room([111, 100]), 5);
        assert!(
            Snapped {
                left: -1,
                top: 0,
                w: 10,
                h: 10
            }
            .room([100, 100])
                < 0
        );
    }

    /// The top bar at every common scale: the islands' 4 px film (scaled) is exactly what the default look needs, so
    /// the overlay draws whole, and its draw rect is inside the window.
    #[test]
    fn a_top_bar_island_fits_its_window_at_every_scale() {
        for dpi in [96u32, 120, 144, 168, 192, 240, 288] {
            let strip = crate::bar::scale(37, dpi);
            let top = crate::bar::scale(5, dpi).min(strip);
            let h = strip - top;
            let window = [2560u32, (strip + crate::bar::scale(4, dpi)) as u32];
            let s = Snapped {
                left: crate::bar::scale(6, dpi),
                top,
                w: 600,
                h,
            };
            let p = overlay_params(
                &look(),
                [s.w as f32, s.h as f32],
                (h / 2) as f32,
                dpi,
                s.room(window),
            )
            .unwrap_or_else(|| panic!("dpi {dpi}: no overlay"));
            assert!(
                inside(draw_rect(&p, s), window),
                "dpi {dpi}: {:?}",
                draw_rect(&p, s)
            );
            assert!(p.shadow_opacity > 0.0, "dpi {dpi}: the film is kept");
        }
    }

    /// The dock window reaches only `bottom_gap` (6 px) below the glass, less than the 9 px the shadow wants: the
    /// shadow shrinks to the room instead of the glass being refused.
    #[test]
    fn the_dock_shadow_shrinks_to_the_thin_film_below_it() {
        let (w, h) = (700i32, 79i32);
        let window = [(w + 18) as u32, (79 + 9 + 6) as u32];
        let s = Snapped {
            left: 9,
            top: 9,
            w,
            h,
        };
        assert_eq!(s.room(window), 6);
        let full = overlay_params(&look(), [w as f32, h as f32], 30.0, 96, 9).expect("9 px room");
        assert_eq!(full.resolve().margin, 9);
        let p = overlay_params(&look(), [w as f32, h as f32], 30.0, 96, 6).expect("fits in 6 px");
        assert!(p.resolve().margin <= 6 && p.shadow_opacity > 0.0);
        assert!(inside(draw_rect(&p, s), window));
        assert!(p.shadow_radius_rel < full.shadow_radius_rel);
    }

    #[test]
    fn a_flat_panel_has_a_body_and_no_edge_and_fits_where_a_glass_edge_does_not() {
        let size = [1920.0, 37.0];
        let flat = flat_glass_params(&look(), size, 0.0, 96, 2).expect("fits in 2 px");
        assert_eq!(
            (
                flat.rim_peak,
                flat.glow_top,
                flat.glow_bottom,
                flat.edge_dark,
                flat.shadow_opacity
            ),
            (0.0, 0.0, 0.0, 0.0, 0.0)
        );
        assert_eq!(
            (
                flat.lens_disp_rel,
                flat.lens_height_px,
                flat.chroma_max,
                flat.dispersion
            ),
            (0.0, 0.0, 0.0, 0.0)
        );
        assert_eq!(flat.resolve().margin, 2);
        // The body is the glass's: same blur, veil and opacity as the normal glass of the same size.
        let normal = glass_params(&look(), size, 0.0, 96, 40).expect("fits");
        assert_eq!(
            (flat.opacity, flat.appearance, flat.scheme, flat.size_px),
            (
                normal.opacity,
                normal.appearance,
                normal.scheme,
                normal.size_px
            )
        );
        // A normal glass with its shadow and dark line needs more than the flat panel's 2 px.
        assert!(normal.resolve().margin > 2);
        assert!(
            flat_glass_params(&look(), size, 0.0, 96, 1).is_none(),
            "less than the minimum margin is refused"
        );
    }

    #[test]
    fn the_overlay_degrades_in_order_and_refuses_below_two_pixels() {
        let size = [300.0, 40.0];
        // Room 2: the shadow (4.4 px of reach) shrinks to it, the dark line (2 px) stays.
        let p = overlay_params(&look(), size, 20.0, 96, 2).expect("2 px");
        assert!(p.edge_dark > 0.0 && p.shadow_opacity > 0.0 && p.resolve().margin <= 2);
        // Room 1 or less: nothing fits, not even the dark line.
        assert!(overlay_params(&look(), size, 20.0, 96, 1).is_none());
        assert!(overlay_params(&look(), size, 20.0, 96, -3).is_none());
        // An empty piece has no overlay.
        assert!(overlay_params(&look(), [0.0, 40.0], 0.0, 96, 10).is_none());
        assert!(overlay_params(&look(), [f32::NAN, 40.0], 0.0, 96, 10).is_none());
    }

    #[test]
    fn hairlines_follow_the_dpi_rule_with_a_floor() {
        let at = |dpi| base_params(&look(), [100.0, 32.0], 16.0, dpi);
        // 100 %: half the 2x values, floored at 0.7 px.
        assert!((at(96).rim_width_px - 0.8).abs() < 1e-5);
        assert!((at(96).dark_width_px - 0.7).abs() < 1e-5);
        assert!((at(96).dark_offset_px - 0.25).abs() < 1e-5);
        // 200 %: the measured values.
        assert!((at(192).rim_width_px - 1.6).abs() < 1e-5);
        assert!((at(192).dark_width_px - 1.0).abs() < 1e-5);
    }

    #[test]
    fn the_shadow_is_weaker_on_the_light_scheme() {
        let dark = base_params(
            &Look {
                scheme: 0.0,
                ..look()
            },
            [100.0, 32.0],
            16.0,
            96,
        );
        let light = base_params(
            &Look {
                scheme: 1.0,
                ..look()
            },
            [100.0, 32.0],
            16.0,
            96,
        );
        assert!((dark.shadow_opacity - 0.05).abs() < 1e-6);
        assert!((light.shadow_opacity - 0.0325).abs() < 1e-6);
        assert!(light.scheme > dark.scheme);
    }

    #[test]
    fn high_contrast_is_a_plain_opaque_panel_with_a_dark_edge() {
        let hc = Look {
            paint: Paint::HighContrast([0.0, 0.0, 0.0]),
            opacity: 0.4,
            ..look()
        };
        let p = overlay_params(&hc, [300.0, 40.0], 20.0, 96, 4).expect("fits");
        assert_eq!(
            (p.shadow_opacity, p.rim_peak, p.glow_top, p.glow_bottom),
            (0.0, 0.0, 0.0, 0.0)
        );
        assert_eq!(p.edge_dark, 1.0);
        let s = sprite_look(&hc, [300.0, 40.0], 20.0, 96);
        assert_eq!((s.opacity, s.fallback), (1.0, [0.0, 0.0, 0.0, 1.0]));
    }

    #[test]
    fn a_tint_sprite_is_fully_opaque_whatever_the_glass_opacity() {
        let faint = Look {
            opacity: 0.3,
            paint: Paint::Tint,
            ..look()
        };
        let s = sprite_look(&faint, [300.0, 40.0], 20.0, 96);
        assert_eq!((s.opacity, s.fallback[3]), (1.0, 1.0));
        let glass = sprite_look(
            &Look {
                opacity: 0.3,
                ..look()
            },
            [300.0, 40.0],
            20.0,
            96,
        );
        assert!(
            (glass.opacity - 0.3).abs() < 1e-6,
            "the glass keeps its opacity"
        );
    }

    #[test]
    fn the_scheme_moves_the_sprite_veil_and_the_overlay_together() {
        let dark = Look {
            scheme: 0.0,
            ..look()
        };
        let a = sprite_look(&dark, [300.0, 40.0], 20.0, 96);
        let b = sprite_look(&look(), [300.0, 40.0], 20.0, 96);
        assert!(a.veil.base[0] < b.veil.base[0]);
        let pa = overlay_params(&dark, [300.0, 40.0], 20.0, 96, 4).unwrap();
        let pb = overlay_params(&look(), [300.0, 40.0], 20.0, 96, 4).unwrap();
        assert!(pa.resolve().overlay_body < pb.resolve().overlay_body);
        assert!(pa.overlay && pb.overlay);
    }
}

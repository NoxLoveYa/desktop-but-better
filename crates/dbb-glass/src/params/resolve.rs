//! `GlassParams::resolve`: Appearance and the size-relative fields turned into pixel values.

use super::GlassParams;
use crate::blur::{max_sigma_px, pad_px};

/// Smallest draw margin: room for the dark line that falls just outside the silhouette.
const MIN_MARGIN_PX: u32 = 2;
/// Appearance of a glass whose `appearance` is NaN.
const DEFAULT_APPEARANCE: f32 = 0.5;
/// Documented range of `dispersion` (0..0.05).
pub(super) const MAX_DISPERSION: f32 = 0.05;
/// Smallest `rim_power` that reaches the shader: `pow(0, 0)` would be NaN.
pub(super) const MIN_RIM_POWER: f32 = 1e-3;

/// Veil colour and slope per scheme: `V(l) = base + slope * l` (docs/liquid-glass-look.md,
/// "Veil and scheme"). Light: measured on the macOS 27 dock and a HIG disc. Dark: one point.
pub(super) const VEIL_LIGHT_BASE: [f32; 3] = [0.59, 0.59, 0.60];
pub(super) const VEIL_LIGHT_SLOPE: f32 = 0.53;
pub(super) const VEIL_DARK_BASE: [f32; 3] = [0.12, 0.12, 0.14];
pub(super) const VEIL_DARK_SLOPE: f32 = 0.50;
/// Luma of the typical backdrop the overlay is matched at, light and dark scheme (the doc's
/// "Default mode (option B)": `b0` is the veil mix at this luma).
const OVERLAY_LUMA_LIGHT: f32 = 0.35;
const OVERLAY_LUMA_DARK: f32 = 0.10;
const LUMA: [f32; 3] = [0.2126, 0.7152, 0.0722];

/// Values worked out from `GlassParams` once per change (`GlassParams::resolve`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Resolved {
    /// Blur sigma in full-resolution px; 0 when the blur is off.
    pub sigma_px: f32,
    /// Blur resolution divisor: 1, 2, 4 or 8.
    pub decimation: u32,
    /// How much of the veil colour replaces the blurred backdrop, 0..1 (0.22 at appearance 0,
    /// 0.27 at 1).
    pub veil_amount: f32,
    /// Red/blue travel split (0 from appearance 0.5 up).
    pub chroma: f32,
    /// Veil colour `base` of `V(luma) = base + slope * luma`, mixed between the dark and the
    /// light scheme by `GlassParams::scheme`.
    pub veil_base_rgb: [f32; 3],
    /// Veil `slope` of `V(luma) = base + slope * luma`; the veil is lighter over dark content.
    pub veil_slope: f32,
    /// Luma `b0`, 0..1, of the body the overlay (`GlassParams::overlay`) is matched at: the
    /// veil mix over a grey backdrop of luma 0.35 (light scheme) or 0.10 (dark), mixed by
    /// `scheme`. About 0.46 and 0.12 at appearance 0.5. A DWM body of this luma gets the
    /// shader's hairlines and dark line exactly.
    pub overlay_body: f32,
    /// Width of the lens band in px (`lens_depth_rel` times the shorter side).
    pub lens_depth_px: f32,
    /// How far the backdrop lookup moves inward at the edge, px.
    pub lens_disp_px: f32,
    /// Width of the inner glow in px.
    pub glow_width_px: f32,
    /// Length over which the shadow fades out, px.
    pub shadow_radius_px: f32,
    /// Shadow offset in px, positive = down.
    pub shadow_offset_px: f32,
    /// Draw margin in px: `margin_px`, or more where the dark line, shadow or spill reach.
    pub margin: u32,
    /// Size of the draw rect in px (glass plus margin on both sides, `draw_rect`). The blur
    /// chain rounds its region up to a multiple of the decimation, so its reach depends on it.
    pub draw_size: [u32; 2],
}

impl Resolved {
    /// True when the blur chain runs.
    pub fn blurs(&self) -> bool {
        self.sigma_px > 0.0
    }

    /// Sigma, in full-resolution px, to give `BlurChain`: `sigma_px` capped at what a chain of
    /// this decimation supports (`MAX_SIGMA` per pass, in decimated pixels). Automatic
    /// decimation keeps `sigma_px` under the cap up to 80 px (decimation 8, 10 per pass);
    /// above that, which a glass with a shorter side over 320 px reaches at appearance 1 (or
    /// any size with `blur_scale` above 1), the chain is clamped to 80 px and the glass gets
    /// less blur than resolved. A decimation pinned too low for the sigma (`blur_decimation`
    /// 1 at sigma 40) is clamped the same way. Everything that builds or plans a chain reads
    /// this.
    pub fn chain_sigma_px(&self) -> f32 {
        if self.blurs() {
            self.sigma_px.min(max_sigma_px(self.decimation))
        } else {
            0.0
        }
    }

    /// Same as the `decimation` field (already 1, 2, 4 or 8). Kept for `glass-preview`, which
    /// calls it; use the field.
    pub fn chain_decimation(&self) -> u32 {
        self.decimation
    }

    /// Pixels the blur reads beyond the draw rect on every side, on top of the draw rect
    /// itself: `pad_px` (kernel radius times decimation), the rows and columns the chain
    /// rounds its region up by (the draw size modulo the decimation, on the right and bottom
    /// only, the larger of the two used on every side), and 1 px of safety. 0 when the blur
    /// is off. A capture that feeds the chain must cover the draw rect grown by this (and the
    /// glass's draw rect is the glass grown by `margin`); otherwise the clamp-to-edge sampler
    /// repeats the capture's edge into the blur. `tests/blur.rs` checks it against what the
    /// GPU reads.
    pub fn blur_reach_px(&self) -> u32 {
        if !self.blurs() {
            return 0;
        }
        let slack = |n: u32| n.next_multiple_of(self.decimation) - n;
        let rounding = slack(self.draw_size[0]).max(slack(self.draw_size[1]));
        pad_px(self.chain_sigma_px(), self.decimation) + rounding + 1
    }
}

/// `x` clamped to 0..=1; NaN counts as 0.
pub(super) fn unit(x: f32) -> f32 {
    if x.is_nan() {
        0.0
    } else {
        x.clamp(0.0, 1.0)
    }
}

/// Blur sigma as a fraction of the shorter side, by appearance (geometric steps through the
/// three points 1.5 / 3 / 40 px on a 160 px glass; the default was 6 px until the check C
/// retune of docs/liquid-glass-look.md, section 4). The result is not capped here: one chain
/// blurs at most 80 px (`Resolved::chain_sigma_px`), which a glass with a shorter side over
/// 320 px passes at appearance 1.
pub(super) fn sigma_rel(appearance: f32) -> f32 {
    const ULTRA_CLEAR: f32 = 0.009375;
    const DEFAULT: f32 = 0.01875;
    const TINTED: f32 = 0.25;
    let a = appearance.clamp(0.0, 1.0);
    if a <= 0.5 {
        ULTRA_CLEAR * (DEFAULT / ULTRA_CLEAR).powf(a / 0.5)
    } else {
        DEFAULT * (TINTED / DEFAULT).powf((a - 0.5) / 0.5)
    }
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

impl GlassParams {
    /// Resolves Appearance and the size-relative fields into pixel values, and the draw
    /// margin. Cheap; call it where a decision needs the numbers.
    ///
    /// On the default 400x160 glass the blur sigma is 1.5, 3 and 40 px at appearance 0, 0.5
    /// and 1, and the blur picks its own decimation:
    ///
    /// ```
    /// use dbb_glass::GlassParams;
    ///
    /// let at = |appearance| GlassParams { appearance, ..Default::default() }.resolve();
    /// for (appearance, sigma, decimation) in [(0.0, 1.5, 1), (0.5, 3.0, 1), (1.0, 40.0, 8)] {
    ///     let r = at(appearance);
    ///     assert!((r.sigma_px - sigma).abs() < 1e-3, "{appearance}: {}", r.sigma_px);
    ///     assert_eq!(r.decimation, decimation);
    /// }
    /// // The draw rect is the glass plus the margin on every side (18 px at the defaults).
    /// assert_eq!(at(0.5).margin, 18);
    /// assert_eq!(at(0.5).draw_size, [436, 196]);
    /// ```
    pub fn resolve(&self) -> Resolved {
        let min_side = self.min_side();
        let a = if self.appearance.is_nan() {
            DEFAULT_APPEARANCE
        } else {
            self.appearance.clamp(0.0, 1.0)
        };

        // The overlay reads nothing, so it blurs nothing.
        let sigma_px = if self.blur_scale > 0.0 && !self.overlay {
            sigma_rel(a) * min_side * self.blur_scale
        } else {
            0.0
        };
        // Per-pass sigma (in decimated px) stays within 3 to 10 above decimation 1: 12 / 4 =
        // 3, 36 / 8 = 4.5, 80 / 8 = 10.
        let decimation = match self.blur_decimation {
            d @ (1 | 2 | 4 | 8) => d,
            _ if sigma_px < 4.0 => 1,
            _ if sigma_px < 12.0 => 2,
            _ if sigma_px < 36.0 => 4,
            _ => 8,
        };
        let veil_amount = unit(
            if a <= 0.5 {
                lerp(0.22, 0.25, a / 0.5)
            } else {
                lerp(0.25, 0.27, (a - 0.5) / 0.5)
            } * self.veil_scale,
        );
        let chroma = self.chroma_max * (1.0 - smoothstep(0.0, 0.5, a));

        let scheme = self.scheme.clamp(0.0, 1.0);
        let veil_base_rgb = [0, 1, 2].map(|c| lerp(VEIL_DARK_BASE[c], VEIL_LIGHT_BASE[c], scheme));
        let veil_slope = lerp(VEIL_DARK_SLOPE, VEIL_LIGHT_SLOPE, scheme);
        // Body over a grey backdrop of luma `l`: `mix(l, saturate(base + slope * l), amount)`.
        let grey = lerp(OVERLAY_LUMA_DARK, OVERLAY_LUMA_LIGHT, scheme);
        let overlay_body: f32 = (0..3)
            .map(|c| {
                let veil = (veil_base_rgb[c] + veil_slope * grey).clamp(0.0, 1.0);
                LUMA[c] * lerp(grey, veil, veil_amount)
            })
            .sum();

        let shadow_radius_px = self.shadow_radius_rel * min_side;
        let shadow_offset_px = self.shadow_offset_rel * min_side;

        let margin = self.margin(shadow_radius_px, shadow_offset_px);

        Resolved {
            sigma_px,
            decimation,
            veil_amount,
            chroma,
            veil_base_rgb,
            veil_slope,
            overlay_body,
            lens_depth_px: self.lens_depth_rel * min_side,
            lens_disp_px: unit(self.lens_disp_rel) * min_side,
            glow_width_px: self.glow_rel * min_side,
            shadow_radius_px,
            shadow_offset_px,
            margin,
            draw_size: self.draw_size(margin),
        }
    }

    /// Extra pixels rasterised around the glass: the shadow, the spill and the dark line reach.
    fn margin(&self, shadow_radius_px: f32, shadow_offset_px: f32) -> u32 {
        // The shadow fades out `shadow_radius_px + |offset|` outside the silhouette; the spill
        // reads `spill_dist_px` outside it, plus one pixel for the bilinear tap; the dark line
        // is a Gaussian centred `dark_offset_px` inside the silhouette, visible out to about
        // 2.5 widths (past that it is under half an 8-bit level).
        let mut margin = self.margin_px.max(MIN_MARGIN_PX);
        if self.shadow_opacity > 0.0 {
            let reach = shadow_radius_px.max(0.0) + shadow_offset_px.abs();
            margin = margin.max(reach.ceil() as u32);
        }
        if self.spill > 0.0 && !self.overlay {
            margin = margin.max(self.spill_dist_px.max(0.0).ceil() as u32 + 1);
        }
        if self.edge_dark > 0.0 {
            let reach = 2.5 * self.dark_width_px - self.dark_offset_px;
            margin = margin.max(reach.ceil().max(0.0) as u32);
        }
        margin
    }

    /// Size of the draw rect for this margin: the glass plus the margin on both sides, 0 for
    /// a glass without area.
    fn draw_size(&self, margin: u32) -> [u32; 2] {
        let [w, h] = self.size();
        if w < 1.0 || h < 1.0 {
            return [0, 0];
        }
        [w, h].map(|side| (side as u32).saturating_add(margin.saturating_mul(2)))
    }
}

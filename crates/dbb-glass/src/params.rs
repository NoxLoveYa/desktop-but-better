//! Parameters of the reference look and of the reworked look, and their GPU packing.

use crate::{
    blur::{max_sigma_px, pad_px},
    gpu::Rect,
};

/// Glass size used everywhere: the 400x160 px pill of the brief (aspect 2.5 = 1.0 : 0.4).
pub const GLASS_W: u32 = 400;
pub const GLASS_H: u32 = 160;

/// Reference parameters, exactly `GLASS_SHAPE` / `GLASS_LOOK` of liquid-glass-webgpu.
#[derive(Clone, Copy, Debug)]
pub struct RefParams {
    pub width: f32,
    pub height: f32,
    pub radius: f32,
    pub lens_refraction: f32,
    pub sharp: f32,
    pub f0: f32,
    pub dispersion: f32,
    pub spec_power: f32,
    pub edge_highlight: f32,
    pub rim_strength: f32,
    pub fresnel: f32,
}

impl Default for RefParams {
    fn default() -> Self {
        Self {
            width: 1.0,
            height: 0.4,
            radius: 0.3,
            lens_refraction: 0.3,
            sharp: 0.5,
            f0: 0.04,
            dispersion: 0.008,
            spec_power: 32.0,
            edge_highlight: 2.0,
            rim_strength: 0.15,
            fresnel: 0.3,
        }
    }
}

impl RefParams {
    /// Reference look values with the shape of a pixel-space glass: the canvas is the glass
    /// box, so width 1.0 and height 1/aspect fill it, `radius` 0.3 means 0.15 * aspect * height
    /// (see the README), i.e. `radius = 2 * radius_px / width_px`, and the lens depth is
    /// `lens_refraction * height_px`.
    pub fn for_glass(size_px: [f32; 2], corner_radius_px: f32, lens_depth_px: f32) -> Self {
        let [w, h] = size_px;
        Self {
            width: 1.0,
            height: h / w,
            radius: 2.0 * corner_radius_px / w,
            lens_refraction: lens_depth_px / h,
            ..Self::default()
        }
    }

    /// Same 15 floats as `packGlassUniforms`, padded to the 64 byte struct size.
    pub fn pack(&self, canvas: Rect) -> [f32; 16] {
        [
            canvas.x as f32,
            canvas.y as f32,
            canvas.w as f32,
            canvas.h as f32,
            self.width,
            self.height,
            self.radius,
            self.lens_refraction,
            self.sharp,
            self.f0,
            self.dispersion,
            self.spec_power,
            self.edge_highlight,
            self.rim_strength,
            self.fresnel,
            0.0,
        ]
    }
}

/// Floats in the glass uniform: 13 vec4 = 208 bytes, the layout of `struct Glass` in
/// glass.wgsl (see `GlassParams::pack`).
pub const GLASS_UNIFORM_FLOATS: usize = 52;
/// Bytes of the glass uniform buffer.
pub const GLASS_UNIFORM_BYTES: u64 = GLASS_UNIFORM_FLOATS as u64 * 4;

/// Smallest draw margin: room for the dark line that falls just outside the silhouette.
const MIN_MARGIN_PX: u32 = 2;
/// Appearance of a glass whose `appearance` is NaN.
const DEFAULT_APPEARANCE: f32 = 0.5;
/// Documented range of `dispersion` (0..0.05).
const MAX_DISPERSION: f32 = 0.05;
/// Smallest `rim_power` that reaches the shader: `pow(0, 0)` would be NaN.
const MIN_RIM_POWER: f32 = 1e-3;

/// Veil colour and slope per scheme: `V(l) = base + slope * l` (docs/liquid-glass-look.md,
/// "Veil and scheme"). Light: measured on the macOS 27 dock and a HIG disc. Dark: one point.
const VEIL_LIGHT_BASE: [f32; 3] = [0.59, 0.59, 0.60];
const VEIL_LIGHT_SLOPE: f32 = 0.53;
const VEIL_DARK_BASE: [f32; 3] = [0.12, 0.12, 0.14];
const VEIL_DARK_SLOPE: f32 = 0.50;

/// Reworked glass, the macOS 27 Liquid Glass look of `docs/liquid-glass-look.md`.
///
/// Lengths are in real pixels, except the `_rel` fields: fractions of the shorter side of the
/// glass. Several inputs are not used directly: `resolve` turns Appearance and the `_rel`
/// fields into pixel values once per change, and `draw_rect`, `pack`, the blur chain and the
/// scene planner all read the resolved values.
///
/// Out-of-range values are clamped where they are read (`resolve`, `pack`): `opacity`,
/// `appearance`, `scheme`, the veil amount, `edge_dark` to 0..1, `lens_disp_rel` to 0..1 (the
/// lookup then stays inside the glass, so inside the blurred region), `dispersion` to
/// 0..0.05, `rim_power` to at least 0.001, the corner radius to half the shorter side. A NaN
/// `size_px` is invalid and counts as 0 (an empty glass), a NaN `appearance` as the default
/// 0.5; NaN in the fields clamped to 0..1 counts as 0.
#[derive(Clone, Debug)]
pub struct GlassParams {
    // Shape.
    pub size_px: [f32; 2],
    /// Corner radius (0.34 of the height matches the macOS dock). Keep it at or above the
    /// resolved lens band (`lens_depth_rel * min(w, h)`): below that the lens displacement
    /// shows a crease on the corner diagonals, where the edge normal jumps. Clamped to half
    /// the shorter side.
    pub corner_radius_px: f32,
    /// Minimum extra pixels rasterised around the glass; the resolved margin is larger when
    /// the dark line, the shadow or the spill need it (`Resolved::margin`).
    pub margin_px: u32,
    /// Glass opacity, 0..1. Multiplies the whole premultiplied output (glass and film).
    pub opacity: f32,
    // Appearance (the macOS 27 slider).
    /// 0 ultra-clear, 0.5 default, 1 fully tinted. Drives the blur, the veil amount and the
    /// chromatic fringe.
    pub appearance: f32,
    /// Veil colour: 0 dark, 1 light.
    pub scheme: f32,
    /// Multiplies the blur sigma from Appearance; 0 skips the blur passes.
    pub blur_scale: f32,
    /// 0 = automatic from the sigma, else 1 / 2 / 4 / 8.
    pub blur_decimation: u32,
    /// Multiplies the veil amount from Appearance.
    pub veil_scale: f32,
    /// 1 = unchanged, 0 = grey.
    pub saturation: f32,
    // Lens.
    /// Width of the bending band, fraction of the shorter side.
    pub lens_depth_rel: f32,
    /// How far the lookup moves inward at the edge, fraction of the shorter side.
    pub lens_disp_rel: f32,
    /// Apparent lens thickness; only drives the normal (Fresnel and colour spread).
    pub lens_height_px: f32,
    pub f0: f32,
    pub fresnel: f32,
    /// Extra red/blue spread from the lens normal; 0 by default.
    pub dispersion: f32,
    /// Red/blue travel split at ultra-clear; fades to 0 at appearance 0.5.
    pub chroma_max: f32,
    // Edge light.
    /// Gaussian width of the bright hairline.
    pub rim_width_px: f32,
    /// Hairline brightness where the edge faces the light.
    pub rim_peak: f32,
    /// Edge facing away from the light, relative to the top.
    pub rim_back: f32,
    /// Exponent of `max(normal . light, 0)`; 2 reproduces the HIG disc measurement.
    pub rim_power: f32,
    /// Inner glow width, fraction of the shorter side.
    pub glow_rel: f32,
    pub glow_top: f32,
    pub glow_bottom: f32,
    /// Optional colour spill from the backdrop just outside the edge (off by default).
    pub spill: f32,
    pub spill_dist_px: f32,
    /// Direction towards the light: x right, y down. Only xy is used (default: straight up).
    pub light_dir: [f32; 3],
    // Dark edge.
    pub edge_dark: f32,
    pub dark_width_px: f32,
    /// Centre of the dark line, px inside the silhouette.
    pub dark_offset_px: f32,
    // Shadow.
    pub shadow_opacity: f32,
    pub shadow_radius_rel: f32,
    /// Positive = down.
    pub shadow_offset_rel: f32,
    /// Less shadow over bright backdrops.
    pub shadow_light_cut: f32,
    // Debug.
    /// Outline the draw rect (glass + margin) in magenta, for tools. Off in every render
    /// of the spike CLI.
    pub debug_rect: bool,
}

impl Default for GlassParams {
    fn default() -> Self {
        Self {
            size_px: [GLASS_W as f32, GLASS_H as f32],
            corner_radius_px: 60.0,
            margin_px: 4,
            opacity: 1.0,
            appearance: 0.5,
            scheme: 1.0,
            blur_scale: 1.0,
            blur_decimation: 0,
            veil_scale: 1.0,
            saturation: 1.0,
            lens_depth_rel: 0.24,
            lens_disp_rel: 0.35,
            lens_height_px: 48.0,
            f0: 0.04,
            fresnel: 0.0,
            dispersion: 0.0,
            chroma_max: 0.015,
            rim_width_px: 1.6,
            rim_peak: 0.59,
            rim_back: 0.95,
            rim_power: 2.0,
            glow_rel: 0.035,
            glow_top: 0.04,
            glow_bottom: 0.07,
            spill: 0.0,
            spill_dist_px: 6.0,
            light_dir: [0.0, -1.0, 0.2],
            edge_dark: 0.5,
            dark_width_px: 1.0,
            dark_offset_px: 0.5,
            shadow_opacity: 0.05,
            shadow_radius_rel: 0.09,
            shadow_offset_rel: 0.02,
            shadow_light_cut: 0.7,
            debug_rect: false,
        }
    }
}

/// Values worked out from `GlassParams` once per change (`GlassParams::resolve`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Resolved {
    /// Blur sigma in full-resolution px; 0 when the blur is off.
    pub sigma_px: f32,
    /// Blur resolution divisor: 1, 2, 4 or 8.
    pub decimation: u32,
    pub veil_amount: f32,
    /// Red/blue travel split (0 from appearance 0.5 up).
    pub chroma: f32,
    pub veil_base_rgb: [f32; 3],
    pub veil_slope: f32,
    pub lens_depth_px: f32,
    pub lens_disp_px: f32,
    pub glow_width_px: f32,
    pub shadow_radius_px: f32,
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
fn unit(x: f32) -> f32 {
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
fn sigma_rel(appearance: f32) -> f32 {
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
    /// `size_px` with NaN and negative sizes as 0.
    fn size(&self) -> [f32; 2] {
        self.size_px
            .map(|side| if side.is_nan() { 0.0 } else { side.max(0.0) })
    }

    fn min_side(&self) -> f32 {
        let [w, h] = self.size();
        w.min(h)
    }

    /// Resolves Appearance and the size-relative fields into pixel values, and the draw
    /// margin. Cheap; call it where a decision needs the numbers.
    pub fn resolve(&self) -> Resolved {
        let min_side = self.min_side();
        let a = if self.appearance.is_nan() {
            DEFAULT_APPEARANCE
        } else {
            self.appearance.clamp(0.0, 1.0)
        };

        let sigma_px = if self.blur_scale > 0.0 {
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

        let shadow_radius_px = self.shadow_radius_rel * min_side;
        let shadow_offset_px = self.shadow_offset_rel * min_side;

        // The shadow fades out `shadow_radius_px + |offset|` outside the silhouette; the spill
        // reads `spill_dist_px` outside it, plus one pixel for the bilinear tap; the dark line
        // is a Gaussian centred `dark_offset_px` inside the silhouette, visible out to about
        // 2.5 widths (past that it is under half an 8-bit level).
        let mut margin = self.margin_px.max(MIN_MARGIN_PX);
        if self.shadow_opacity > 0.0 {
            let reach = shadow_radius_px.max(0.0) + shadow_offset_px.abs();
            margin = margin.max(reach.ceil() as u32);
        }
        if self.spill > 0.0 {
            margin = margin.max(self.spill_dist_px.max(0.0).ceil() as u32 + 1);
        }
        if self.edge_dark > 0.0 {
            let reach = 2.5 * self.dark_width_px - self.dark_offset_px;
            margin = margin.max(reach.ceil().max(0.0) as u32);
        }

        Resolved {
            sigma_px,
            decimation,
            veil_amount,
            chroma,
            veil_base_rgb,
            veil_slope,
            lens_depth_px: self.lens_depth_rel * min_side,
            lens_disp_px: unit(self.lens_disp_rel) * min_side,
            glow_width_px: self.glow_rel * min_side,
            shadow_radius_px,
            shadow_offset_px,
            margin,
            draw_size: self.draw_size(margin),
        }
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

    /// These params with the blur pinned: resolved sigma `sigma_px` (0 turns the blur off) and
    /// decimation `decimation` (0 = automatic), whatever Appearance says. For tools and tests
    /// that compare blur settings; the product drives the blur with Appearance.
    pub fn with_blur(mut self, sigma_px: f32, decimation: u32) -> Self {
        let at_scale_one = sigma_rel(self.appearance) * self.min_side();
        self.blur_scale = if sigma_px > 0.0 && at_scale_one > 0.0 {
            // Step the scale by single ulps until `resolve` gives exactly `sigma_px`: the
            // kernel size depends on `ceil(3 * sigma)`, which float noise on 2.0 would flip.
            let mut scale = sigma_px / at_scale_one;
            for _ in 0..4 {
                let got = at_scale_one * scale;
                if got == sigma_px {
                    break;
                }
                let bits = scale.to_bits();
                scale = f32::from_bits(if got > sigma_px { bits - 1 } else { bits + 1 });
            }
            scale
        } else {
            0.0
        };
        self.blur_decimation = decimation;
        self
    }

    /// Pixel rect to rasterise for a glass whose centre is at `centre` on the backdrop:
    /// the glass plus the resolved margin. A glass without area has an empty rect.
    pub fn draw_rect(&self, centre: [i32; 2]) -> Rect {
        let [w, h] = self.resolve().draw_size;
        if w == 0 || h == 0 {
            return Rect {
                x: centre[0],
                y: centre[1],
                w: 0,
                h: 0,
            };
        }
        Rect {
            x: centre[0] - (w / 2) as i32,
            y: centre[1] - (h / 2) as i32,
            w,
            h,
        }
    }

    /// 13 vec4 = 208 bytes, the layout of `struct Glass` in glass.wgsl.
    pub fn pack(
        &self,
        rect: Rect,
        target_origin: [f32; 2],
        backdrop_size: [u32; 2],
        blur_region: Rect,
    ) -> [f32; GLASS_UNIFORM_FLOATS] {
        let [bw, bh] = backdrop_size;
        let r = self.resolve();
        let [size_w, size_h] = self.size();
        let (half_w, half_h) = (size_w / 2.0, size_h / 2.0);
        // The corner cannot be rounder than the shorter half side (a pill is the limit).
        let corner_radius = if self.corner_radius_px.is_nan() {
            0.0
        } else {
            self.corner_radius_px.clamp(0.0, half_w.min(half_h))
        };
        let key = {
            let [x, y, _] = self.light_dir;
            let len = x.hypot(y);
            if len > 1e-6 {
                [x / len, y / len]
            } else {
                [0.0, -1.0]
            }
        };
        [
            // 0 target_rect
            target_origin[0],
            target_origin[1],
            rect.w as f32,
            rect.h as f32,
            // 1 backdrop
            rect.x as f32,
            rect.y as f32,
            bw as f32,
            bh as f32,
            // 2 blur_region
            blur_region.x as f32,
            blur_region.y as f32,
            blur_region.w as f32,
            blur_region.h as f32,
            // 3 shape
            half_w,
            half_h,
            corner_radius,
            unit(self.opacity),
            // 4 lens
            r.lens_depth_px,
            self.lens_height_px,
            r.lens_disp_px,
            if self.dispersion.is_nan() {
                0.0
            } else {
                self.dispersion.clamp(0.0, MAX_DISPERSION)
            },
            // 5 rim
            self.rim_width_px,
            self.rim_peak,
            self.rim_back,
            // `max` also turns NaN into the floor; the shader's `pow` needs a positive power.
            self.rim_power.max(MIN_RIM_POWER),
            // 6 glow
            r.glow_width_px,
            self.glow_top,
            self.glow_bottom,
            r.chroma,
            // 7 edge
            unit(self.edge_dark),
            self.dark_width_px,
            self.dark_offset_px,
            self.spill,
            // 8 veil
            r.veil_base_rgb[0],
            r.veil_base_rgb[1],
            r.veil_base_rgb[2],
            r.veil_amount,
            // 9 tone
            r.veil_slope,
            self.saturation,
            self.f0,
            self.fresnel,
            // 10 shadow
            self.shadow_opacity,
            r.shadow_radius_px,
            r.shadow_offset_px,
            self.shadow_light_cut,
            // 11 misc
            self.spill_dist_px,
            if self.debug_rect { 1.0 } else { 0.0 },
            0.0,
            0.0,
            // 12 light
            key[0],
            key[1],
            0.0,
            0.0,
        ]
    }

    /// Apply a `name=value` override from the command line.
    pub fn set(&mut self, name: &str, value: &str) -> Result<(), String> {
        let num = |v: &str| v.parse::<f32>().map_err(|e| format!("{name}: {e}"));
        match name {
            "corner_radius_px" => self.corner_radius_px = num(value)?,
            "margin_px" => self.margin_px = num(value)? as u32,
            "opacity" => self.opacity = num(value)?,
            "appearance" => self.appearance = num(value)?,
            "scheme" => self.scheme = num(value)?,
            "blur_scale" => self.blur_scale = num(value)?,
            "blur_decimation" => {
                self.blur_decimation = match value {
                    "0" | "1" | "2" | "4" | "8" => value.parse().unwrap_or(0),
                    _ => return Err("blur_decimation wants 0, 1, 2, 4 or 8".into()),
                }
            }
            "veil_scale" => self.veil_scale = num(value)?,
            "saturation" => self.saturation = num(value)?,
            "lens_depth_rel" => self.lens_depth_rel = num(value)?,
            "lens_disp_rel" => self.lens_disp_rel = num(value)?,
            "lens_height_px" => self.lens_height_px = num(value)?,
            "f0" => self.f0 = num(value)?,
            "fresnel" => self.fresnel = num(value)?,
            "dispersion" => self.dispersion = num(value)?,
            "chroma_max" => self.chroma_max = num(value)?,
            "rim_width_px" => self.rim_width_px = num(value)?,
            "rim_peak" => self.rim_peak = num(value)?,
            "rim_back" => self.rim_back = num(value)?,
            "rim_power" => self.rim_power = num(value)?,
            "glow_rel" => self.glow_rel = num(value)?,
            "glow_top" => self.glow_top = num(value)?,
            "glow_bottom" => self.glow_bottom = num(value)?,
            "spill" => self.spill = num(value)?,
            "spill_dist_px" => self.spill_dist_px = num(value)?,
            "edge_dark" => self.edge_dark = num(value)?,
            "dark_width_px" => self.dark_width_px = num(value)?,
            "dark_offset_px" => self.dark_offset_px = num(value)?,
            "shadow_opacity" => self.shadow_opacity = num(value)?,
            "shadow_radius_rel" => self.shadow_radius_rel = num(value)?,
            "shadow_offset_rel" => self.shadow_offset_rel = num(value)?,
            "shadow_light_cut" => self.shadow_light_cut = num(value)?,
            "debug_rect" => self.debug_rect = value == "true" || value == "1",
            "light_dir" => {
                let parts: Vec<f32> = value.split(',').filter_map(|p| p.parse().ok()).collect();
                if parts.len() != 3 {
                    return Err("light_dir wants x,y,z".into());
                }
                self.light_dir = [parts[0], parts[1], parts[2]];
            }
            _ => return Err(format!("unknown parameter {name}")),
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blur::MAX_SIGMA;

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-3
    }

    #[test]
    fn resolve_sigma_follows_appearance() {
        let at = |appearance: f32| {
            GlassParams {
                appearance,
                ..GlassParams::default()
            }
            .resolve()
        };
        // 400x160 glass: the three anchor points.
        let (a0, a5, a10) = (at(0.0), at(0.5), at(1.0));
        assert!(close(a0.sigma_px, 1.5), "{}", a0.sigma_px);
        assert!(close(a5.sigma_px, 3.0), "{}", a5.sigma_px);
        assert!(close(a10.sigma_px, 40.0), "{}", a10.sigma_px);
        assert_eq!((a0.decimation, a5.decimation, a10.decimation), (1, 1, 8));
        // Geometric steps on each half: sqrt(1.5 * 3) and sqrt(3 * 40).
        let (a25, a75) = (at(0.25), at(0.75));
        assert!(close(a25.sigma_px, 2.1213), "{}", a25.sigma_px);
        assert!(close(a75.sigma_px, 10.9545), "{}", a75.sigma_px);
        assert_eq!((a25.decimation, a75.decimation), (1, 2));
        // Continuous across 0.5.
        assert!((at(0.4999).sigma_px - at(0.5001).sigma_px).abs() < 0.01);
        // Veil and chroma ends.
        assert!(close(a0.veil_amount, 0.22) && close(a5.veil_amount, 0.25));
        assert!(close(a10.veil_amount, 0.27));
        assert!(close(a0.chroma, 0.015) && a5.chroma == 0.0 && a10.chroma == 0.0);
        // Sigma is relative to the shorter side.
        let big = GlassParams {
            size_px: [800.0, 320.0],
            ..GlassParams::default()
        };
        assert!(close(big.resolve().sigma_px, 6.0));
    }

    #[test]
    fn blur_scale_and_decimation_override() {
        let off = GlassParams {
            blur_scale: 0.0,
            ..GlassParams::default()
        };
        assert_eq!(off.resolve().sigma_px, 0.0);
        assert!(!off.resolve().blurs());
        let double = GlassParams {
            blur_scale: 2.0,
            blur_decimation: 1,
            ..GlassParams::default()
        };
        let r = double.resolve();
        assert!(close(r.sigma_px, 6.0));
        assert_eq!(r.decimation, 1);
        // Automatic decimation follows the scaled sigma.
        let auto = GlassParams {
            blur_scale: 2.0,
            ..GlassParams::default()
        };
        assert_eq!(auto.resolve().decimation, 2);
        let pinned = GlassParams::default().with_blur(2.0, 2);
        let r = pinned.resolve();
        assert!(close(r.sigma_px, 2.0));
        assert_eq!(r.decimation, 2);
        assert_eq!(
            GlassParams::default().with_blur(0.0, 0).resolve().sigma_px,
            0.0
        );
    }

    #[test]
    fn with_blur_is_exact() {
        for size in [
            [100.0, 40.0],
            [200.0, 100.0],
            [300.0, 110.0],
            [112.0, 56.0],
            [400.0, 160.0],
        ] {
            for sigma in [0.5f32, 1.0, 2.0, 3.0, 6.0, 10.0] {
                let p = GlassParams {
                    size_px: size,
                    ..GlassParams::default()
                }
                .with_blur(sigma, 0);
                assert_eq!(p.resolve().sigma_px, sigma, "{size:?} sigma {sigma}");
            }
        }
    }

    #[test]
    fn chain_settings_stay_inside_the_kernel_cap() {
        let tinted = GlassParams {
            appearance: 1.0,
            ..GlassParams::default()
        }
        .resolve();
        // The tinted end gets its true sigma: eighth resolution, 5 per pass.
        assert!(close(tinted.sigma_px, 40.0));
        assert!(close(tinted.chain_sigma_px(), 40.0));
        assert_eq!(tinted.decimation, 8);
        assert_eq!(tinted.chain_decimation(), tinted.decimation);
        let default = GlassParams::default().resolve();
        assert!(close(default.chain_sigma_px(), 3.0));
        assert_eq!(default.decimation, 1);
        let clear = GlassParams {
            appearance: 0.0,
            ..GlassParams::default()
        }
        .resolve();
        assert_eq!(clear.decimation, 1);
        // Automatic decimation keeps every sigma of the slider under the per-pass cap.
        for step in 0..=100 {
            let r = GlassParams {
                appearance: step as f32 / 100.0,
                ..GlassParams::default()
            }
            .resolve();
            assert!(r.chain_sigma_px() == r.sigma_px, "appearance {step}%");
            assert!(r.sigma_px / r.decimation as f32 <= MAX_SIGMA);
        }
        // The thresholds of the automatic rule: 4, 12 and 36 px.
        let at = |sigma: f32| {
            GlassParams::default()
                .with_blur(sigma, 0)
                .resolve()
                .decimation
        };
        assert_eq!(
            [3.9, 4.0, 11.9, 12.0, 35.9, 36.0, 80.0].map(at),
            [1, 2, 2, 4, 4, 8, 8]
        );
        // Past 80 px the chain is capped, whatever the shorter side: a 400x400 glass at
        // appearance 1 resolves to 100 px and blurs 80.
        let large = GlassParams {
            size_px: [400.0, 400.0],
            appearance: 1.0,
            ..GlassParams::default()
        }
        .resolve();
        assert!(close(large.sigma_px, 100.0));
        assert_eq!(large.decimation, 8);
        assert!(close(large.chain_sigma_px(), 80.0));
        // A pinned decimation too low for the sigma is clamped to the cap.
        let pinned = GlassParams {
            blur_decimation: 1,
            ..GlassParams {
                appearance: 1.0,
                ..GlassParams::default()
            }
        }
        .resolve();
        assert_eq!(pinned.chain_sigma_px(), MAX_SIGMA);
        // Off: no chain, no reach.
        let off = GlassParams {
            blur_scale: 0.0,
            ..GlassParams::default()
        }
        .resolve();
        assert_eq!((off.chain_sigma_px(), off.blur_reach_px()), (0.0, 0));
    }

    #[test]
    fn blur_reach_follows_the_chain() {
        let at = |appearance: f32| {
            GlassParams {
                appearance,
                ..GlassParams::default()
            }
            .resolve()
            .blur_reach_px()
        };
        // Pad (kernel radius times decimation), the rounding of the region, 1 px of safety.
        // The draw rect is 436x196 here, a multiple of 1, 2 and 4, 4 modulo 8.
        assert_eq!(at(0.0), 6 + 1); // sigma 1.5, 1x: radius 6
        assert_eq!(at(0.5), 10 + 1); // sigma 3, 1x: radius 10
        assert_eq!(at(0.75), 36 + 1); // sigma 11, 2x: sigma 5.5, radius 18
        assert_eq!(at(1.0), 128 + 4 + 1); // sigma 40, 8x: sigma 5, radius 16; 436, 196 round up by 4
    }

    #[test]
    fn blur_reach_counts_the_rows_the_region_is_rounded_up_by() {
        // Draw rect 4 + 80 + 4 = 88 wide, 4 + 41 + 4 = 49 high. Sigma 2 decimated px at every
        // decimation: radius 6, pad 6 * d. The region is rounded up to a multiple of d, so the
        // chain reads 49 -> 50, 52, 56 rows (1, 3, 7 more) below the draw rect than above it.
        let reach = |decimation: u32| {
            GlassParams {
                size_px: [80.0, 41.0],
                shadow_opacity: 0.0,
                ..GlassParams::default()
            }
            .with_blur(2.0 * decimation as f32, decimation)
            .resolve()
            .blur_reach_px()
        };
        assert_eq!(reach(1), 6 + 1);
        assert_eq!(reach(2), 12 + 1 + 1);
        assert_eq!(reach(4), 24 + 3 + 1);
        assert_eq!(reach(8), 48 + 7 + 1);
    }

    #[test]
    fn margin_covers_the_dark_line() {
        let wide = GlassParams {
            shadow_opacity: 0.0,
            margin_px: 0,
            dark_width_px: 4.0,
            dark_offset_px: -1.0,
            ..GlassParams::default()
        };
        // ceil(2.5 * 4 + 1) = 11 px outside the silhouette.
        assert_eq!(wide.resolve().margin, 11);
        // No dark line, no margin for it.
        let none = GlassParams {
            edge_dark: 0.0,
            ..wide.clone()
        };
        assert_eq!(none.resolve().margin, 2);
        // The default line (1 px wide, 0.5 inside) needs no more than the minimum.
        let default = GlassParams {
            shadow_opacity: 0.0,
            margin_px: 0,
            ..GlassParams::default()
        };
        assert_eq!(default.resolve().margin, 2);
        // An offset that moves the line inward leaves the margin alone, never underflows.
        let inward = GlassParams {
            dark_offset_px: 50.0,
            ..default
        };
        assert_eq!(inward.resolve().margin, 2);
    }

    #[test]
    fn pack_clamps_what_the_shader_cannot_take() {
        let rect = GlassParams::default().draw_rect([100, 100]);
        let pack = |p: &GlassParams| p.pack(rect, [0.0; 2], [1000, 1000], rect);
        // rim.w = floats 23: `pow(0, 0)` is NaN, so the power has a floor.
        for power in [0.0, -1.0, f32::NAN] {
            let data = pack(&GlassParams {
                rim_power: power,
                ..GlassParams::default()
            });
            assert_eq!(data[23], MIN_RIM_POWER, "rim_power {power}");
        }
        assert_eq!(pack(&GlassParams::default())[23], 2.0);
        // Corner radius: at most half the shorter side (80 for 400x160), never negative.
        let corner = |radius: f32| {
            pack(&GlassParams {
                corner_radius_px: radius,
                ..GlassParams::default()
            })[14]
        };
        assert_eq!(
            [corner(60.0), corner(500.0), corner(-3.0), corner(f32::NAN)],
            [60.0, 80.0, 0.0, 0.0]
        );
        // Dark edge 0..1, dispersion 0..0.05 (floats 28 and 19), NaN counts as 0.
        let edge = |v: f32| {
            pack(&GlassParams {
                edge_dark: v,
                ..GlassParams::default()
            })[28]
        };
        assert_eq!(
            [edge(0.5), edge(3.0), edge(-1.0), edge(f32::NAN)],
            [0.5, 1.0, 0.0, 0.0]
        );
        let dispersion = |v: f32| {
            pack(&GlassParams {
                dispersion: v,
                ..GlassParams::default()
            })[19]
        };
        assert_eq!(
            [
                dispersion(0.02),
                dispersion(1.0),
                dispersion(-1.0),
                dispersion(f32::NAN)
            ],
            [0.02, 0.05, 0.0, 0.0]
        );
    }

    #[test]
    fn resolve_clamps_veil_and_lens_travel() {
        // Veil amount stays 0..1 whatever veil_scale is.
        let veil = |scale: f32| {
            GlassParams {
                veil_scale: scale,
                ..GlassParams::default()
            }
            .resolve()
            .veil_amount
        };
        assert!(close(veil(1.0), 0.25));
        assert_eq!([veil(100.0), veil(-2.0), veil(f32::NAN)], [1.0, 0.0, 0.0]);
        // The lens lookup never travels further than the shorter side (160 px), so it stays
        // inside the glass and the blurred region.
        let travel = |rel: f32| {
            GlassParams {
                lens_disp_rel: rel,
                ..GlassParams::default()
            }
            .resolve()
            .lens_disp_px
        };
        assert!(close(travel(0.35), 56.0));
        assert_eq!(
            [travel(5.0), travel(-1.0), travel(f32::NAN)],
            [160.0, 0.0, 0.0]
        );
    }

    #[test]
    fn nan_sizes_and_appearance_are_sanitised() {
        // A NaN side is an empty glass, not a glass as big as the other side.
        for size in [
            [f32::NAN, 100.0],
            [100.0, f32::NAN],
            [f32::NAN, f32::NAN],
            [-5.0, 100.0],
        ] {
            let p = GlassParams {
                size_px: size,
                ..GlassParams::default()
            };
            assert_eq!(p.draw_rect([50, 50]).w, 0, "{size:?}");
            assert_eq!(p.resolve().sigma_px, 0.0, "{size:?}");
            // `pack` must not panic on it.
            let rect = p.draw_rect([50, 50]);
            p.pack(rect, [0.0; 2], [100, 100], rect);
        }
        // A NaN appearance is the default appearance.
        let nan = GlassParams {
            appearance: f32::NAN,
            ..GlassParams::default()
        };
        assert_eq!(nan.resolve(), GlassParams::default().resolve());
        // A huge size does not overflow the draw rect.
        let huge = GlassParams {
            size_px: [1e10, 100.0],
            ..GlassParams::default()
        };
        assert_eq!(huge.draw_rect([0, 0]).w, u32::MAX);
    }

    #[test]
    fn margin_rule() {
        // Defaults: shadow radius 14.4 + offset 3.2 -> 18.
        assert_eq!(GlassParams::default().resolve().margin, 18);
        let no_shadow = GlassParams {
            shadow_opacity: 0.0,
            ..GlassParams::default()
        };
        assert_eq!(no_shadow.resolve().margin, 4);
        let tiny = GlassParams {
            shadow_opacity: 0.0,
            margin_px: 0,
            ..GlassParams::default()
        };
        assert_eq!(tiny.resolve().margin, 2);
        let spill = GlassParams {
            shadow_opacity: 0.0,
            margin_px: 0,
            spill: 0.2,
            spill_dist_px: 6.0,
            ..GlassParams::default()
        };
        assert_eq!(spill.resolve().margin, 7);
        let wide = GlassParams {
            margin_px: 40,
            ..GlassParams::default()
        };
        assert_eq!(wide.resolve().margin, 40);
    }

    #[test]
    fn draw_rect_uses_the_resolved_margin() {
        let p = GlassParams::default();
        let r = p.draw_rect([960, 540]);
        assert_eq!((r.w, r.h), (436, 196));
        // The glass itself spans x 760..1159, y 460..619.
        assert_eq!((r.x + 18, r.y + 18), (760, 460));
        let empty = GlassParams {
            size_px: [0.0, 0.0],
            ..GlassParams::default()
        };
        assert_eq!(empty.draw_rect([10, 10]).w, 0);
    }

    #[test]
    fn scheme_mixes_the_veil() {
        let at = |scheme: f32| {
            GlassParams {
                scheme,
                ..GlassParams::default()
            }
            .resolve()
        };
        assert_eq!(at(1.0).veil_base_rgb, VEIL_LIGHT_BASE);
        assert_eq!(at(1.0).veil_slope, VEIL_LIGHT_SLOPE);
        assert_eq!(at(0.0).veil_base_rgb, VEIL_DARK_BASE);
        assert!(close(at(0.5).veil_slope, 0.515));
    }

    #[test]
    fn size_relative_values() {
        let r = GlassParams::default().resolve();
        assert!(close(r.lens_depth_px, 38.4));
        assert!(close(r.lens_disp_px, 56.0));
        assert!(close(r.glow_width_px, 5.6));
        assert!(close(r.shadow_radius_px, 14.4));
        assert!(close(r.shadow_offset_px, 3.2));
    }

    #[test]
    fn pack_layout_and_opacity() {
        let p = GlassParams {
            opacity: 0.25,
            ..GlassParams::default()
        };
        let rect = p.draw_rect([960, 540]);
        let data = p.pack(rect, [0.0, 0.0], [1920, 1080], rect);
        assert_eq!(data.len() * 4, GLASS_UNIFORM_BYTES as usize);
        assert_eq!(data[12..15], [200.0, 80.0, 60.0]);
        assert_eq!(data[15], 0.25);
        // light: straight up.
        assert_eq!(data[48..50], [0.0, -1.0]);
        // Opacity is clamped to 0..1.
        let over = GlassParams {
            opacity: 3.0,
            ..GlassParams::default()
        };
        assert_eq!(over.pack(rect, [0.0; 2], [1, 1], rect)[15], 1.0);
        assert_eq!(
            GlassParams::default().pack(rect, [0.0; 2], [1, 1], rect)[15],
            1.0
        );
    }

    #[test]
    fn set_accepts_new_names_and_rejects_removed_ones() {
        let mut p = GlassParams::default();
        p.set("appearance", "0.25").unwrap();
        p.set("blur_decimation", "4").unwrap();
        p.set("opacity", "0.5").unwrap();
        assert_eq!((p.appearance, p.blur_decimation, p.opacity), (0.25, 4, 0.5));
        assert!(p.set("blur_decimation", "3").is_err());
        for removed in [
            "rim_falloff",
            "rim_intensity",
            "edge_highlight",
            "rim_strength",
            "spec_strength",
            "spec_power",
            "spec_back",
            "blur_sigma_px",
            "lens_depth_px",
            "blur_half_res",
        ] {
            let err = p.set(removed, "1").unwrap_err();
            assert_eq!(err, format!("unknown parameter {removed}"));
        }
    }
}

// Default shape values derived from https://github.com/arya3d/liquid-glass-webgpu
// (src/glassUniforms.ts), Copyright (c) 2026 arya3d, MIT License.
// See THIRD_PARTY_NOTICES.md at the repo root.

//! [`GlassParams`]: every setting of the glass look, the values worked out from them, and
//! their packing into the shader's uniform buffer.
//!
//! * `mod.rs` (this file): the settings struct, its defaults, `draw_rect` and `with_blur`.
//! * `resolve`: [`GlassParams::resolve`] turns Appearance and the size-relative (`_rel`)
//!   fields into pixel values ([`Resolved`]): blur sigma and decimation, veil amount, margin,
//!   draw size. Everything that builds a blur chain or plans a frame reads the resolved values.
//! * `pack`: [`GlassParams::pack`] writes the 13-vec4 (208-byte) uniform of `glass.wgsl`.
//! * `names`: [`GlassParams::set`] sets one field from a `name=value` string, for command
//!   lines ([`ParamError`] says why it refused).
//!
//! Appearance is the one slider a user sees: 0 is ultra-clear, 0.5 the default, 1 fully
//! tinted. It drives the blur sigma, the veil amount and the chromatic fringe; the other fields
//! are for tuning the look. The meaning of each field is on the field; the design and the
//! measurements behind the defaults are in `docs/liquid-glass-look.md`.

use crate::geom::Rect;

mod names;
mod pack;
mod resolve;
#[cfg(test)]
mod tests;

pub use names::ParamError;
use resolve::sigma_rel;
pub use resolve::Resolved;

/// Width of the default glass: the 400x160 px pill of the brief (aspect 2.5 = 1.0 : 0.4).
pub const GLASS_W: u32 = 400;
/// Height of the default glass (see [`GLASS_W`]).
pub const GLASS_H: u32 = 160;

/// Floats in the glass uniform: 13 vec4 = 208 bytes, the layout of `struct Glass` in
/// glass.wgsl (see `GlassParams::pack`).
pub const GLASS_UNIFORM_FLOATS: usize = 52;
/// Bytes of the glass uniform buffer.
pub const GLASS_UNIFORM_BYTES: u64 = GLASS_UNIFORM_FLOATS as u64 * 4;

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
///
/// `GlassParams::default()` is the 400x160 px look the defaults were tuned on. Struct update
/// syntax is the usual way to change a few fields:
///
/// ```
/// use dbb_glass::GlassParams;
///
/// let params = GlassParams {
///     size_px: [1280.0, 37.0],
///     corner_radius_px: 18.5,
///     appearance: 0.0, // ultra-clear
///     ..GlassParams::default()
/// };
/// // Appearance 0 on a 37 px high glass blurs with sigma 0.009375 * 37 px.
/// assert!((params.resolve().sigma_px - 0.346875).abs() < 1e-4);
/// ```
#[derive(Clone, Debug)]
pub struct GlassParams {
    // Shape.
    /// Glass size in px, width then height. Does not include the margin: see
    /// [`draw_rect`](Self::draw_rect).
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
    /// Schlick base reflectance of the Fresnel term.
    pub f0: f32,
    /// Strength of the Fresnel brightening, `body * (1 + fresnel * F)`; 0 by default.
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
    /// Gain of the inner glow where the edge faces the light.
    pub glow_top: f32,
    /// Gain of the inner glow where the edge faces away from the light.
    pub glow_bottom: f32,
    /// Optional colour spill from the backdrop just outside the edge (off by default).
    pub spill: f32,
    /// How far outside the edge the spill reads the backdrop, px.
    pub spill_dist_px: f32,
    /// Direction towards the light: x right, y down. Only xy is used (default: straight up).
    pub light_dir: [f32; 3],
    // Dark edge.
    /// Strength of the dark line along the silhouette, 0..1; 0 turns it off.
    pub edge_dark: f32,
    /// Gaussian width of the dark line, px.
    pub dark_width_px: f32,
    /// Centre of the dark line, px inside the silhouette.
    pub dark_offset_px: f32,
    // Shadow.
    /// Strength of the drop shadow; 0 turns it off.
    pub shadow_opacity: f32,
    /// Length over which the shadow fades out, fraction of the shorter side.
    pub shadow_radius_rel: f32,
    /// Shadow offset, fraction of the shorter side. Positive = down.
    pub shadow_offset_rel: f32,
    /// Less shadow over bright backdrops.
    pub shadow_light_cut: f32,
    // Overlay.
    /// Overlay-only glass (the default mode, option B, of `docs/liquid-glass-look.md`): the
    /// pass draws only what does not depend on the backdrop, for a window whose body DWM's
    /// host backdrop brush already blurs and veils. Premultiplied `(C, alpha)`: the hairlines
    /// and the inner glow as white (or black) at the alpha that reproduces the shader's result
    /// over a body of [`Resolved::overlay_body`], the dark line as black, and the film outside
    /// the shape. No lens, no chroma, no veil, no blur, no spill and no backdrop read (the
    /// shadow's `shadow_light_cut` does not apply: set `shadow_opacity` per scheme instead).
    /// A scene plans it as an independent glass without blur chain, so it costs one pass and
    /// never makes another glass dependent. `Appearance` still drives the veil amount inside
    /// `overlay_body`; the blur settings are ignored.
    pub overlay: bool,
    // Debug.
    /// Outline the draw rect (glass + margin) in magenta, for tools. Never set by a product
    /// build.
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
            overlay: false,
            debug_rect: false,
        }
    }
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
}

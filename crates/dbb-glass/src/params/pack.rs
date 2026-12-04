//! `GlassParams::pack`: the uniform layout of glass.wgsl.

use super::{
    resolve::{unit, MAX_DISPERSION, MIN_RIM_POWER},
    GlassParams, GLASS_UNIFORM_FLOATS,
};
use crate::geom::Rect;

impl GlassParams {
    /// The glass uniform: 13 vec4 = 208 bytes, the layout of `struct Glass` in glass.wgsl.
    /// Order of the vec4s: `target_rect`, `backdrop`, `blur_region`, `shape`, `lens`, `rim`,
    /// `glow`, `edge`, `veil`, `tone`, `shadow`, `misc`, `light`.
    ///
    /// `rect` is the draw rect on the backdrop, `target_origin` where it sits in the render
    /// target (its own corner for Composite, `[0, 0]` for Layer), `backdrop_size` the size of
    /// the backdrop texture, and `blur_region` the backdrop region
    /// the blurred texture covers. Out-of-range values are clamped here, see [`GlassParams`].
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
            // The overlay reads no backdrop: no spill, and below no shadow light cut.
            if self.overlay { 0.0 } else { self.spill },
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
            if self.overlay {
                0.0
            } else {
                self.shadow_light_cut
            },
            // 11 misc
            self.spill_dist_px,
            if self.debug_rect { 1.0 } else { 0.0 },
            if self.overlay { 1.0 } else { 0.0 },
            if self.overlay { r.overlay_body } else { 0.0 },
            // 12 light
            key[0],
            key[1],
            0.0,
            0.0,
        ]
    }
}

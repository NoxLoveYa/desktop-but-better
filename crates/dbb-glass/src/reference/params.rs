// Derived from https://github.com/arya3d/liquid-glass-webgpu (src/glassUniforms.ts),
// Copyright (c) 2026 arya3d, MIT License. See THIRD_PARTY_NOTICES.md at the repo root.

//! Parameters of the reference look and their GPU packing.

use crate::geom::Rect;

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

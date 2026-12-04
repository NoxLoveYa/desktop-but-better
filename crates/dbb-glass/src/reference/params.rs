// Derived from https://github.com/arya3d/liquid-glass-webgpu (src/glassUniforms.ts),
// Copyright (c) 2026 arya3d, MIT License. See THIRD_PARTY_NOTICES.md at the repo root.

//! Parameters of the reference look and their GPU packing.

use crate::geom::Rect;

/// Reference parameters, exactly `GLASS_SHAPE` / `GLASS_LOOK` of liquid-glass-webgpu.
///
/// The shape fields are in the reference's normalised units: the canvas is the glass box, so
/// `width` 1.0 fills it. [`for_glass`](Self::for_glass) maps a pixel-space glass onto them.
#[derive(Clone, Copy, Debug)]
pub struct RefParams {
    /// Glass width as a fraction of the canvas width (1.0 fills it).
    pub width: f32,
    /// Glass height as a fraction of the canvas width.
    pub height: f32,
    /// Corner radius in the reference's normalised units.
    pub radius: f32,
    /// Depth of the lens band as a fraction of the glass height.
    pub lens_refraction: f32,
    /// Edge softness of the silhouette: the coverage ramps over this distance.
    pub sharp: f32,
    /// Schlick base reflectance of the Fresnel term.
    pub f0: f32,
    /// Red/blue spread of the backdrop lookup.
    pub dispersion: f32,
    /// Exponent of the Blinn specular highlight.
    pub spec_power: f32,
    /// How much the Fresnel term brightens the edge ring.
    pub edge_highlight: f32,
    /// Strength of the rim light.
    pub rim_strength: f32,
    /// Strength of the Fresnel brightening of the body.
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

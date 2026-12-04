//! Parameters of the reference look and of the reworked look, and their GPU packing.

use crate::gpu::Rect;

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

/// Reworked glass. Every length is in real pixels.
#[derive(Clone, Debug)]
pub struct GlassParams {
    // Shape.
    pub size_px: [f32; 2],
    /// Corner radius (reference: radius 0.3 -> 0.15 * aspect * height = 60 px).
    pub corner_radius_px: f32,
    /// Extra pixels rasterised around the glass (anti-aliasing, future shadow).
    pub margin_px: u32,
    // Lens.
    /// Distance from the edge over which the lens bends the backdrop (reference: 0.3 * height).
    pub lens_depth_px: f32,
    /// Apparent lens thickness; only drives the normal (Fresnel, specular, dispersion).
    pub lens_height_px: f32,
    pub f0: f32,
    pub dispersion: f32,
    pub fresnel: f32,
    // Rim band (change 1).
    pub rim_width_px: f32,
    /// Exponent of the band falloff: 1 - t, raised to this power.
    pub rim_falloff: f32,
    /// Peak brightness of the band, before the Fresnel boost.
    pub rim_intensity: f32,
    /// How much Fresnel boosts the band: band * rim_intensity * (1 + fresnel * edge_highlight).
    pub edge_highlight: f32,
    /// Weight of the soft inner glow `(1 - facing)^3` kept from the reference.
    pub rim_strength: f32,
    // Directional specular (change 2).
    pub spec_strength: f32,
    pub spec_power: f32,
    /// Strength of the opposite (bottom-right) light relative to the key light.
    pub spec_back: f32,
    /// Direction towards the key light: x right, y down, z toward the viewer.
    pub light_dir: [f32; 3],
    // Pre-blur (change 3).
    pub blur_sigma_px: f32,
    /// Run the blur at half resolution (decided from the benchmark, see README).
    pub blur_half_res: bool,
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
            lens_depth_px: 48.0,
            lens_height_px: 48.0,
            f0: 0.04,
            dispersion: 0.002,
            fresnel: 0.1,
            rim_width_px: 4.0,
            rim_falloff: 1.3,
            rim_intensity: 0.2,
            edge_highlight: 0.2,
            rim_strength: 0.03,
            spec_strength: 0.35,
            spec_power: 2.5,
            spec_back: 0.35,
            light_dir: [-0.7, -0.7, 0.2],
            blur_sigma_px: 2.0,
            blur_half_res: false,
            debug_rect: false,
        }
    }
}

impl GlassParams {
    /// Pixel rect to rasterise for a glass whose centre is at `centre` on the backdrop.
    pub fn draw_rect(&self, centre: [i32; 2]) -> Rect {
        let m = self.margin_px;
        let w = self.size_px[0] as u32 + 2 * m;
        let h = self.size_px[1] as u32 + 2 * m;
        Rect {
            x: centre[0] - (w / 2) as i32,
            y: centre[1] - (h / 2) as i32,
            w,
            h,
        }
    }

    /// 9 vec4 = 144 bytes, the layout of `struct Glass` in glass.wgsl.
    pub fn pack(
        &self,
        rect: Rect,
        target_origin: [f32; 2],
        backdrop_size: [u32; 2],
        blur_region: Rect,
    ) -> [f32; 36] {
        let [bw, bh] = backdrop_size;
        [
            target_origin[0],
            target_origin[1],
            rect.w as f32,
            rect.h as f32,
            rect.x as f32,
            rect.y as f32,
            bw as f32,
            bh as f32,
            blur_region.x as f32,
            blur_region.y as f32,
            blur_region.w as f32,
            blur_region.h as f32,
            self.size_px[0] / 2.0,
            self.size_px[1] / 2.0,
            self.corner_radius_px,
            0.0,
            self.lens_depth_px,
            self.lens_height_px,
            self.f0,
            self.dispersion,
            self.rim_width_px,
            self.rim_falloff,
            self.rim_intensity,
            self.edge_highlight,
            self.spec_strength,
            self.spec_power,
            self.spec_back,
            self.fresnel,
            self.rim_strength,
            if self.debug_rect { 1.0 } else { 0.0 },
            0.0,
            0.0,
            self.light_dir[0],
            self.light_dir[1],
            self.light_dir[2],
            0.0,
        ]
    }

    /// Apply a `name=value` override from the command line.
    pub fn set(&mut self, name: &str, value: &str) -> Result<(), String> {
        let num = |v: &str| v.parse::<f32>().map_err(|e| format!("{name}: {e}"));
        match name {
            "corner_radius_px" => self.corner_radius_px = num(value)?,
            "margin_px" => self.margin_px = num(value)? as u32,
            "lens_depth_px" => self.lens_depth_px = num(value)?,
            "lens_height_px" => self.lens_height_px = num(value)?,
            "f0" => self.f0 = num(value)?,
            "dispersion" => self.dispersion = num(value)?,
            "fresnel" => self.fresnel = num(value)?,
            "rim_width_px" => self.rim_width_px = num(value)?,
            "rim_falloff" => self.rim_falloff = num(value)?,
            "rim_intensity" => self.rim_intensity = num(value)?,
            "edge_highlight" => self.edge_highlight = num(value)?,
            "rim_strength" => self.rim_strength = num(value)?,
            "spec_strength" => self.spec_strength = num(value)?,
            "spec_power" => self.spec_power = num(value)?,
            "spec_back" => self.spec_back = num(value)?,
            "blur_sigma_px" => self.blur_sigma_px = num(value)?,
            "blur_half_res" => self.blur_half_res = value == "true" || value == "1",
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

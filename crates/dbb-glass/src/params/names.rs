//! `GlassParams::set`: the `name=value` overrides of the command line.

use super::GlassParams;

impl GlassParams {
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

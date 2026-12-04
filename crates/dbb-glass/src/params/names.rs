//! `GlassParams::set` and `ParamError`: the `name=value` overrides of the command line.

use std::fmt;

use super::GlassParams;

/// Why `GlassParams::set` refused an override.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ParamError {
    /// The value is not a number; `reason` is the parser's message.
    BadNumber {
        /// The parameter that was being set.
        name: String,
        /// The number parser's message.
        reason: String,
    },
    /// The value is not one of the accepted forms; `expected` says which.
    BadValue {
        /// The parameter that was being set.
        name: &'static str,
        /// The accepted forms, for the message.
        expected: &'static str,
    },
    /// No parameter has this name.
    Unknown(String),
}

impl fmt::Display for ParamError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BadNumber { name, reason } => write!(f, "{name}: {reason}"),
            Self::BadValue { name, expected } => write!(f, "{name} wants {expected}"),
            Self::Unknown(name) => write!(f, "unknown parameter {name}"),
        }
    }
}

impl std::error::Error for ParamError {}

impl GlassParams {
    /// Sets one field from a `name=value` override of a command line. `name` is the field name
    /// (every field except `size_px`); numbers parse as `f32` (`margin_px` as an integer),
    /// `blur_decimation` takes 0, 1, 2, 4 or 8, `overlay` and `debug_rect` take `true` or `1`, and
    /// `light_dir` takes `x,y,z`. The value is stored as given: clamping happens where it is
    /// read, see [`GlassParams`].
    ///
    /// ```
    /// use dbb_glass::{GlassParams, ParamError};
    ///
    /// let mut params = GlassParams::default();
    /// params.set("appearance", "0.25")?;
    /// assert_eq!(params.appearance, 0.25);
    /// assert!(matches!(params.set("sigma", "3"), Err(ParamError::Unknown(_))));
    /// # Ok::<(), ParamError>(())
    /// ```
    pub fn set(&mut self, name: &str, value: &str) -> Result<(), ParamError> {
        let num = |v: &str| {
            v.parse::<f32>().map_err(|e| ParamError::BadNumber {
                name: name.to_string(),
                reason: e.to_string(),
            })
        };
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
                    _ => {
                        return Err(ParamError::BadValue {
                            name: "blur_decimation",
                            expected: "0, 1, 2, 4 or 8",
                        })
                    }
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
            "overlay" => self.overlay = value == "true" || value == "1",
            "debug_rect" => self.debug_rect = value == "true" || value == "1",
            "light_dir" => {
                let parts: Vec<f32> = value.split(',').filter_map(|p| p.parse().ok()).collect();
                if parts.len() != 3 {
                    return Err(ParamError::BadValue {
                        name: "light_dir",
                        expected: "x,y,z",
                    });
                }
                self.light_dir = [parts[0], parts[1], parts[2]];
            }
            _ => return Err(ParamError::Unknown(name.to_string())),
        }
        Ok(())
    }
}

//! The table of tunable values: one row per slider, shared by the panel, the per-slider
//! reset and `settings.json`.

use super::Settings;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Group {
    Appearance,
    Shape,
    Lens,
    EdgeLight,
    DarkEdge,
    Shadow,
    Light,
    Reference,
}

impl Group {
    pub const ALL: [Group; 8] = [
        Group::Appearance,
        Group::Shape,
        Group::Lens,
        Group::EdgeLight,
        Group::DarkEdge,
        Group::Shadow,
        Group::Light,
        Group::Reference,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Group::Appearance => "Appearance",
            Group::Shape => "Shape",
            Group::Lens => "Lens",
            Group::EdgeLight => "Edge light",
            Group::DarkEdge => "Dark edge",
            Group::Shadow => "Shadow",
            Group::Light => "Light",
            Group::Reference => "Reference shader look (A/B)",
        }
    }
}

pub struct Field {
    pub key: &'static str,
    pub label: &'static str,
    pub group: Group,
    pub min: f32,
    pub max: f32,
    pub integer: bool,
    pub log: bool,
    pub hint: &'static str,
    pub get: fn(&Settings) -> f32,
    pub set: fn(&mut Settings, f32),
}

macro_rules! kind_int {
    (int) => {
        true
    };
    (lin) => {
        false
    };
    (log) => {
        false
    };
}

macro_rules! kind_log {
    (int) => {
        false
    };
    (lin) => {
        false
    };
    (log) => {
        true
    };
}

macro_rules! field {
    ($key:literal, $label:literal, $group:ident, $min:expr, $max:expr, $kind:ident, $hint:literal,
     |$g:ident| $get:expr, |$s:ident, $v:ident| $set:expr) => {
        Field {
            key: $key,
            label: $label,
            group: Group::$group,
            min: $min,
            max: $max,
            integer: kind_int!($kind),
            log: kind_log!($kind),
            hint: $hint,
            get: |$g| $get,
            set: |$s, $v| $set,
        }
    };
}

pub static FIELDS: &[Field] = &[
    // Shape.
    field!("size_w_px", "Width (px)", Shape, 40.0, 1200.0, int, "Glass width. Mouse wheel on the bubble resizes both.",
        |s| s.glass.size_px[0], |s, v| s.glass.size_px[0] = v.round()),
    field!("size_h_px", "Height (px)", Shape, 24.0, 800.0, int, "Glass height.",
        |s| s.glass.size_px[1], |s, v| s.glass.size_px[1] = v.round()),
    field!("corner_radius_px", "Corner radius (px)", Shape, 0.0, 400.0, lin, "Rounded-box corner radius; half the height makes a pill. Keep it above the lens band to avoid creases.",
        |s| s.glass.corner_radius_px, |s, v| s.glass.corner_radius_px = v),
    field!("margin_px", "Draw margin (px)", Shape, 0.0, 16.0, int, "Minimum extra pixels rasterised around the glass. The shadow and spill can make it larger. Visible with 'show draw rect'.",
        |s| s.glass.margin_px as f32, |s, v| s.glass.margin_px = v.round().max(0.0) as u32),
    // Appearance.
    field!("appearance", "Appearance", Appearance, 0.0, 1.0, lin, "0 ultra-clear, 0.5 default, 1 fully tinted (macOS 27 slider). Changes the blur, so it rebuilds.",
        |s| s.glass.appearance, |s, v| s.glass.appearance = v),
    field!("scheme", "Light scheme", Appearance, 0.0, 1.0, lin, "0 dark, 1 light: the veil colour. Read-only here: the Scheme mode below sets it.",
        |s| s.glass.scheme, |s, v| s.glass.scheme = v),
    field!("blur_scale", "Blur scale", Appearance, 0.0, 3.0, lin, "Multiplies the blur from Appearance; 0 skips the blur passes.",
        |s| s.glass.blur_scale, |s, v| s.glass.blur_scale = v),
    field!("veil_scale", "Veil scale", Appearance, 0.0, 3.0, lin, "Multiplies the veil amount from Appearance.",
        |s| s.glass.veil_scale, |s, v| s.glass.veil_scale = v),
    field!("saturation", "Saturation", Appearance, 0.0, 2.0, lin, "1 = unchanged.",
        |s| s.glass.saturation, |s, v| s.glass.saturation = v),
    field!("opacity", "Glass opacity", Appearance, 0.0, 1.0, lin, "Multiplies the whole glass output, film and shadow included.",
        |s| s.glass.opacity, |s, v| s.glass.opacity = v),
    // Lens.
    field!("lens_depth_rel", "Lens band (x size)", Lens, 0.05, 0.5, lin, "Width of the bending band, fraction of the shorter side.",
        |s| s.glass.lens_depth_rel, |s, v| s.glass.lens_depth_rel = v),
    field!("lens_disp_rel", "Lens travel (x size)", Lens, 0.0, 0.8, lin, "How far the lookup moves inward at the edge.",
        |s| s.glass.lens_disp_rel, |s, v| s.glass.lens_disp_rel = v),
    field!("lens_height_px", "Lens height (px)", Lens, 1.0, 200.0, lin, "Apparent lens thickness; drives the normal (Fresnel, dispersion) only.",
        |s| s.glass.lens_height_px, |s, v| s.glass.lens_height_px = v),
    field!("f0", "Fresnel f0", Lens, 0.0, 0.2, lin, "Schlick base reflectance.",
        |s| s.glass.f0, |s, v| s.glass.f0 = v),
    field!("fresnel", "Fresnel gain", Lens, 0.0, 1.5, lin, "Overall brightening, body * (1 + gain * F). Default 0.",
        |s| s.glass.fresnel, |s, v| s.glass.fresnel = v),
    field!("dispersion", "Dispersion spread", Lens, 0.0, 0.05, lin, "Red/blue spread from the lens normal. Default 0.",
        |s| s.glass.dispersion, |s, v| s.glass.dispersion = v),
    field!("chroma_max", "Chroma at ultra-clear", Lens, 0.0, 0.05, lin, "Red/blue travel split; fades to 0 at appearance 0.5.",
        |s| s.glass.chroma_max, |s, v| s.glass.chroma_max = v),
    // Edge light.
    field!("rim_width_px", "Hairline width (px)", EdgeLight, 0.5, 6.0, lin, "Gaussian width of the bright edge.",
        |s| s.glass.rim_width_px, |s, v| s.glass.rim_width_px = v),
    field!("rim_peak", "Hairline brightness", EdgeLight, 0.0, 1.5, lin, "Added at the edge where it faces the light.",
        |s| s.glass.rim_peak, |s, v| s.glass.rim_peak = v),
    field!("rim_back", "Bottom hairline", EdgeLight, 0.0, 1.5, lin, "Edge facing away from the light, relative to the top.",
        |s| s.glass.rim_back, |s, v| s.glass.rim_back = v),
    field!("rim_power", "Hairline falloff by angle", EdgeLight, 0.5, 8.0, log, "2 = disc measurement; higher keeps the light on the top and bottom.",
        |s| s.glass.rim_power, |s, v| s.glass.rim_power = v),
    field!("glow_rel", "Glow width (x size)", EdgeLight, 0.0, 0.2, lin, "Inner glow width, fraction of the shorter side.",
        |s| s.glass.glow_rel, |s, v| s.glass.glow_rel = v),
    field!("glow_top", "Glow top", EdgeLight, 0.0, 0.3, lin, "",
        |s| s.glass.glow_top, |s, v| s.glass.glow_top = v),
    field!("glow_bottom", "Glow bottom", EdgeLight, 0.0, 0.3, lin, "",
        |s| s.glass.glow_bottom, |s, v| s.glass.glow_bottom = v),
    field!("spill", "Colour spill", EdgeLight, 0.0, 0.5, lin, "Optional, off by default.",
        |s| s.glass.spill, |s, v| s.glass.spill = v),
    field!("spill_dist_px", "Spill distance (px)", EdgeLight, 0.0, 16.0, lin, "",
        |s| s.glass.spill_dist_px, |s, v| s.glass.spill_dist_px = v),
    // Dark edge.
    field!("edge_dark", "Dark edge", DarkEdge, 0.0, 1.0, lin, "macOS 27 darkened outline.",
        |s| s.glass.edge_dark, |s, v| s.glass.edge_dark = v),
    field!("dark_width_px", "Dark edge width (px)", DarkEdge, 0.3, 4.0, lin, "",
        |s| s.glass.dark_width_px, |s, v| s.glass.dark_width_px = v),
    field!("dark_offset_px", "Dark edge inset (px)", DarkEdge, -1.0, 2.0, lin, "Centre of the line, px inside the silhouette.",
        |s| s.glass.dark_offset_px, |s, v| s.glass.dark_offset_px = v),
    // Shadow.
    field!("shadow_opacity", "Shadow", Shadow, 0.0, 0.4, lin, "",
        |s| s.glass.shadow_opacity, |s, v| s.glass.shadow_opacity = v),
    field!("shadow_radius_rel", "Shadow softness (x size)", Shadow, 0.0, 0.3, lin, "Grows the draw margin.",
        |s| s.glass.shadow_radius_rel, |s, v| s.glass.shadow_radius_rel = v),
    field!("shadow_offset_rel", "Shadow offset (x size)", Shadow, -0.1, 0.1, lin, "Positive = down.",
        |s| s.glass.shadow_offset_rel, |s, v| s.glass.shadow_offset_rel = v),
    field!("shadow_light_cut", "Less shadow over light", Shadow, 0.0, 1.0, lin, "",
        |s| s.glass.shadow_light_cut, |s, v| s.glass.shadow_light_cut = v),
    // Light.
    field!("light_azimuth_deg", "Light azimuth (deg)", Light, 0.0, 360.0, lin, "0 = right, 90 = down, 180 = left, 270 = up (default).",
        |s| s.light_azimuth(), |s, v| s.set_light_azimuth(v)),
    // Reference look.
    field!("ref_sharp", "Reference edge sharp", Reference, 0.05, 2.0, lin, "The reference's `sharp` (mask edge softness).",
        |s| s.reference.sharp, |s, v| s.reference.sharp = v),
    field!("ref_f0", "Reference f0", Reference, 0.0, 0.2, lin, "",
        |s| s.reference.f0, |s, v| s.reference.f0 = v),
    field!("ref_dispersion", "Reference dispersion", Reference, 0.0, 0.05, lin, "",
        |s| s.reference.dispersion, |s, v| s.reference.dispersion = v),
    field!("ref_spec_power", "Reference spec power", Reference, 1.0, 128.0, log, "",
        |s| s.reference.spec_power, |s, v| s.reference.spec_power = v),
    field!("ref_edge_highlight", "Reference edge highlight", Reference, 0.0, 6.0, lin, "",
        |s| s.reference.edge_highlight, |s, v| s.reference.edge_highlight = v),
    field!("ref_rim_strength", "Reference rim strength", Reference, 0.0, 0.6, lin, "",
        |s| s.reference.rim_strength, |s, v| s.reference.rim_strength = v),
    field!("ref_fresnel", "Reference fresnel", Reference, 0.0, 1.5, lin, "",
        |s| s.reference.fresnel, |s, v| s.reference.fresnel = v),
];

impl Field {
    pub fn is_default(&self, current: &Settings, defaults: &Settings) -> bool {
        let (a, b) = ((self.get)(current), (self.get)(defaults));
        (a - b).abs() <= 1e-4 * b.abs().max(1.0)
    }
}

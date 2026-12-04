//! Everything the owner can tune, in one table that drives the sliders, the per-slider
//! reset and `settings.json`, so the three cannot drift apart.

use std::path::{Path, PathBuf};

use glass_shader::params::{GlassParams, RefParams};
use serde_json::{Map, Value};

/// Files live next to the crate, wherever the tool is started from.
pub fn crate_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

pub fn settings_path() -> PathBuf {
    crate_dir().join("settings.json")
}

pub fn out_dir() -> PathBuf {
    crate_dir().join("out")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Card {
    Off,
    Dark,
    Light,
    /// Self-test only (not selectable, not in the file): the whole window drawn in solid
    /// magenta, so a backdrop grab that contains the bubble is easy to recognise.
    Probe,
}

impl Card {
    pub fn name(self) -> &'static str {
        match self {
            Card::Off => "off",
            Card::Dark => "dark",
            Card::Light => "light",
            Card::Probe => "probe",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "off" => Some(Card::Off),
            "dark" => Some(Card::Dark),
            "light" => Some(Card::Light),
            _ => None,
        }
    }

    /// Flat grey, in display (gamma) values: what is written to the 8-bit target. The card
    /// is also the backdrop the glass refracts.
    pub fn level(self) -> Option<f32> {
        match self {
            Card::Off | Card::Probe => None,
            Card::Dark => Some(0.12),
            Card::Light => Some(0.90),
        }
    }

    /// Colour the window is cleared to under the glass.
    pub fn clear_rgb(self) -> Option<[f32; 3]> {
        match self {
            Card::Off => None,
            Card::Probe => Some([1.0, 0.0, 1.0]),
            Card::Dark | Card::Light => self.level().map(|l| [l, l, l]),
        }
    }
}

#[derive(Clone)]
pub struct Settings {
    pub glass: GlassParams,
    /// Look values of the reference shader (only the tunable ones are used; its shape comes
    /// from the glass shape, see `RefParams::for_glass`).
    pub reference: RefParams,
    pub blur_enabled: bool,
    pub use_reference: bool,
    /// Live backdrop only: freeze the live capture.
    pub pause_capture: bool,
    /// Snapshot backdrop: re-grab the desktop when a drag ends.
    pub auto_refresh_on_drop: bool,
    pub card: Card,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            glass: GlassParams::default(),
            reference: RefParams::default(),
            blur_enabled: true,
            use_reference: false,
            pause_capture: false,
            auto_refresh_on_drop: true,
            card: Card::Off,
        }
    }
}

impl Settings {
    /// The parameters the renderer gets: the blur checkbox wins over the sigma slider.
    pub fn effective_glass(&self) -> GlassParams {
        let mut p = self.glass.clone();
        if !self.blur_enabled {
            p.blur_sigma_px = 0.0;
        }
        p
    }

    pub fn ref_params(&self) -> RefParams {
        let g = &self.glass;
        let shape = RefParams::for_glass(g.size_px, g.corner_radius_px, g.lens_depth_px);
        RefParams {
            sharp: self.reference.sharp,
            f0: self.reference.f0,
            dispersion: self.reference.dispersion,
            spec_power: self.reference.spec_power,
            edge_highlight: self.reference.edge_highlight,
            rim_strength: self.reference.rim_strength,
            fresnel: self.reference.fresnel,
            ..shape
        }
    }

    pub fn glass_size(&self) -> [u32; 2] {
        [
            self.glass.size_px[0].round().max(1.0) as u32,
            self.glass.size_px[1].round().max(1.0) as u32,
        ]
    }

    /// Light direction as (azimuth, elevation) in degrees. Azimuth runs clockwise on screen
    /// from "right" (0 = right, 90 = down, 180 = left, 270 = up); elevation is the angle
    /// above the screen plane (90 = straight at the viewer).
    pub fn light_angles(&self) -> (f32, f32) {
        let [x, y, z] = self.glass.light_dir;
        let len = (x * x + y * y + z * z).sqrt().max(1e-6);
        let az = y.atan2(x).to_degrees().rem_euclid(360.0);
        let el = (z / len).clamp(-1.0, 1.0).asin().to_degrees();
        (az, el)
    }

    pub fn set_light_angles(&mut self, az: f32, el: f32) {
        let (az, el) = (az.to_radians(), el.to_radians());
        self.glass.light_dir = [el.cos() * az.cos(), el.cos() * az.sin(), el.sin()];
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Group {
    Shape,
    Lens,
    Rim,
    Specular,
    Light,
    Blur,
    Reference,
}

impl Group {
    pub const ALL: [Group; 7] = [
        Group::Shape,
        Group::Lens,
        Group::Rim,
        Group::Specular,
        Group::Light,
        Group::Blur,
        Group::Reference,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Group::Shape => "Shape",
            Group::Lens => "Lens and Fresnel",
            Group::Rim => "Rim band",
            Group::Specular => "Directional specular",
            Group::Light => "Light direction",
            Group::Blur => "Pre-blur",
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
    field!("corner_radius_px", "Corner radius (px)", Shape, 0.0, 400.0, lin, "Rounded-box corner radius; half the height makes a pill.",
        |s| s.glass.corner_radius_px, |s, v| s.glass.corner_radius_px = v),
    field!("margin_px", "Draw margin (px)", Shape, 0.0, 16.0, int, "Extra pixels rasterised around the glass (anti-aliasing room). Visible with 'show draw rect'.",
        |s| s.glass.margin_px as f32, |s, v| s.glass.margin_px = v.round().max(0.0) as u32),
    // Lens.
    field!("lens_depth_px", "Lens depth (px)", Lens, 1.0, 200.0, lin, "Distance from the edge over which the backdrop bends.",
        |s| s.glass.lens_depth_px, |s, v| s.glass.lens_depth_px = v),
    field!("lens_height_px", "Lens height (px)", Lens, 1.0, 200.0, lin, "Apparent lens thickness; drives the normal (Fresnel, specular, dispersion) only.",
        |s| s.glass.lens_height_px, |s, v| s.glass.lens_height_px = v),
    field!("f0", "Fresnel f0", Lens, 0.0, 0.2, lin, "Schlick base reflectance.",
        |s| s.glass.f0, |s, v| s.glass.f0 = v),
    field!("dispersion", "Dispersion", Lens, 0.0, 0.05, lin, "Red/blue spread factor.",
        |s| s.glass.dispersion, |s, v| s.glass.dispersion = v),
    field!("fresnel", "Fresnel gain", Lens, 0.0, 1.5, lin, "Overall brightening lit * (1 + gain * F).",
        |s| s.glass.fresnel, |s, v| s.glass.fresnel = v),
    // Rim band.
    field!("rim_width_px", "Rim width (px)", Rim, 0.5, 24.0, lin, "Width of the rim gradient.",
        |s| s.glass.rim_width_px, |s, v| s.glass.rim_width_px = v),
    field!("rim_falloff", "Rim falloff", Rim, 0.2, 6.0, lin, "Exponent of the band falloff; 1 is linear, higher is tighter.",
        |s| s.glass.rim_falloff, |s, v| s.glass.rim_falloff = v),
    field!("rim_intensity", "Rim intensity", Rim, 0.0, 1.5, lin, "Peak brightness of the band before the Fresnel boost.",
        |s| s.glass.rim_intensity, |s, v| s.glass.rim_intensity = v),
    field!("edge_highlight", "Edge highlight", Rim, 0.0, 4.0, lin, "Fresnel boost of the band.",
        |s| s.glass.edge_highlight, |s, v| s.glass.edge_highlight = v),
    field!("rim_strength", "Inner glow", Rim, 0.0, 0.5, lin, "Soft inner glow (1 - facing)^3 kept from the reference.",
        |s| s.glass.rim_strength, |s, v| s.glass.rim_strength = v),
    // Specular.
    field!("spec_strength", "Specular strength", Specular, 0.0, 2.0, lin, "Directional specular intensity, limited to the rim band.",
        |s| s.glass.spec_strength, |s, v| s.glass.spec_strength = v),
    field!("spec_power", "Specular power", Specular, 0.5, 64.0, log, "Lobe width; higher is a smaller hot spot.",
        |s| s.glass.spec_power, |s, v| s.glass.spec_power = v),
    field!("spec_back", "Back light", Specular, 0.0, 1.5, lin, "Opposite light relative to the key light.",
        |s| s.glass.spec_back, |s, v| s.glass.spec_back = v),
    // Light.
    field!("light_azimuth_deg", "Azimuth (deg)", Light, 0.0, 360.0, lin, "0 = right, 90 = down, 180 = left, 270 = up.",
        |s| s.light_angles().0, |s, v| { let el = s.light_angles().1; s.set_light_angles(v, el) }),
    field!("light_elevation_deg", "Elevation (deg)", Light, 0.0, 90.0, lin, "0 = in the screen plane, 90 = straight at the viewer.",
        |s| s.light_angles().1, |s, v| { let az = s.light_angles().0; s.set_light_angles(az, v) }),
    // Blur.
    field!("blur_sigma_px", "Blur sigma (px)", Blur, 0.0, 10.0, lin, "Gaussian sigma on the backdrop; 0 skips the blur passes.",
        |s| s.glass.blur_sigma_px, |s, v| s.glass.blur_sigma_px = v),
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

/// Integers print as integers; other values are rounded to 5 decimals, so the file shows
/// `0.002`, not `0.0020000000949949026`, and a value that went through the light-angle
/// conversion does not drift in its last digit.
fn number(v: f32, integer: bool) -> Value {
    if integer {
        return Value::from(v.round() as i64);
    }
    let rounded = (f64::from(v) * 1e5).round() / 1e5;
    serde_json::Number::from_f64(rounded).map_or(Value::Null, Value::Number)
}

/// Stable key order: the table order, then the switches.
pub fn to_json(s: &Settings) -> String {
    let mut map = Map::new();
    map.insert("version".into(), Value::from(1));
    for f in FIELDS {
        map.insert(f.key.into(), number((f.get)(s), f.integer));
    }
    map.insert("blur_enabled".into(), Value::Bool(s.blur_enabled));
    map.insert("blur_half_res".into(), Value::Bool(s.glass.blur_half_res));
    map.insert("reference_shader".into(), Value::Bool(s.use_reference));
    map.insert("show_draw_rect".into(), Value::Bool(s.glass.debug_rect));
    map.insert("pause_capture".into(), Value::Bool(s.pause_capture));
    map.insert(
        "auto_refresh_on_drop".into(),
        Value::Bool(s.auto_refresh_on_drop),
    );
    map.insert("test_card".into(), Value::from(s.card.name()));
    let mut text = serde_json::to_string_pretty(&Value::Object(map)).unwrap_or_default();
    text.push('\n');
    text
}

/// Keys that are missing keep `base`; unknown keys are ignored.
pub fn from_json(text: &str, base: &Settings) -> Result<Settings, String> {
    let value: Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
    let obj = value
        .as_object()
        .ok_or("settings.json: expected an object")?;
    let mut s = base.clone();
    for f in FIELDS {
        if let Some(v) = obj.get(f.key) {
            let n = v
                .as_f64()
                .ok_or_else(|| format!("settings.json: {} must be a number", f.key))?;
            (f.set)(&mut s, n as f32);
        }
    }
    let flag = |key: &str, slot: &mut bool| -> Result<(), String> {
        if let Some(v) = obj.get(key) {
            *slot = v
                .as_bool()
                .ok_or_else(|| format!("settings.json: {key} must be true or false"))?;
        }
        Ok(())
    };
    flag("blur_enabled", &mut s.blur_enabled)?;
    flag("blur_half_res", &mut s.glass.blur_half_res)?;
    flag("reference_shader", &mut s.use_reference)?;
    flag("show_draw_rect", &mut s.glass.debug_rect)?;
    flag("pause_capture", &mut s.pause_capture)?;
    flag("auto_refresh_on_drop", &mut s.auto_refresh_on_drop)?;
    if let Some(v) = obj.get("test_card") {
        s.card = v
            .as_str()
            .and_then(Card::from_name)
            .ok_or("settings.json: test_card must be \"off\", \"dark\" or \"light\"")?;
    }
    Ok(s)
}

pub fn load_file(path: &Path, base: &Settings) -> Result<Settings, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    from_json(&text, base)
}

pub fn save_file(path: &Path, s: &Settings) -> Result<(), String> {
    std::fs::write(path, to_json(s)).map_err(|e| format!("{}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_round_trip() {
        let defaults = Settings::default();
        let back = from_json(&to_json(&defaults), &Settings::default()).unwrap();
        for f in FIELDS {
            assert!(f.is_default(&back, &defaults), "{} drifted", f.key);
        }
        assert_eq!(to_json(&back), to_json(&defaults));
    }

    #[test]
    fn json_has_stable_order_and_short_numbers() {
        let text = to_json(&Settings::default());
        let keys: Vec<&str> = text
            .lines()
            .filter_map(|l| l.trim().split('"').nth(1))
            .collect();
        assert_eq!(keys[0], "version");
        assert_eq!(keys[1], "size_w_px");
        assert_eq!(*keys.last().unwrap(), "test_card");
        assert!(text.contains("\"dispersion\": 0.002,"));
        // The live backdrop is a runtime mode, never a saved setting.
        assert!(!text.contains("live"));
    }

    #[test]
    fn partial_file_keeps_defaults() {
        let s = from_json(
            "{ \"corner_radius_px\": 20, \"test_card\": \"dark\" }",
            &Settings::default(),
        )
        .unwrap();
        assert_eq!(s.glass.corner_radius_px, 20.0);
        assert_eq!(s.card, Card::Dark);
        assert_eq!(s.glass.lens_depth_px, 48.0);
    }

    #[test]
    fn bad_values_are_errors() {
        assert!(from_json("{ \"f0\": \"x\" }", &Settings::default()).is_err());
        assert!(from_json("{ \"test_card\": \"pink\" }", &Settings::default()).is_err());
        assert!(from_json("[1]", &Settings::default()).is_err());
    }

    #[test]
    fn light_angles_round_trip() {
        let mut s = Settings::default();
        let (az, el) = s.light_angles();
        assert!((az - 225.0).abs() < 1e-3);
        let before = s.glass.light_dir;
        s.set_light_angles(az, el);
        let len = (before[0].powi(2) + before[1].powi(2) + before[2].powi(2)).sqrt();
        for i in 0..3 {
            assert!((s.glass.light_dir[i] - before[i] / len).abs() < 1e-5);
        }
    }
}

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

/// Where the veil's light/dark scheme comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SchemeMode {
    /// Follows the mean luma of the backdrop under the glass (hysteresis, cross-fade).
    Auto,
    /// Pinned to the light scheme (`scheme` 1).
    Light,
    /// Pinned to the dark scheme (`scheme` 0).
    Dark,
}

impl SchemeMode {
    pub const ALL: [SchemeMode; 3] = [SchemeMode::Auto, SchemeMode::Light, SchemeMode::Dark];

    pub fn name(self) -> &'static str {
        match self {
            SchemeMode::Auto => "auto",
            SchemeMode::Light => "light",
            SchemeMode::Dark => "dark",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|m| m.name() == name)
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
    /// Where `glass.scheme` comes from. `glass.scheme` itself is the value rendered right
    /// now (the app keeps it in step with the mode and the backdrop), so the file holds a
    /// readout, not an input.
    pub scheme_mode: SchemeMode,
    /// Draw the bubble through the glass-shader layer scene: the panel with icons and a label
    /// on top and a glass button above them (`demo.rs`). Off = the single glass, as before.
    pub layers_demo: bool,
    /// Demo: show the glass button.
    pub demo_glass_button: bool,
    /// Demo: the button goes below the icons (z 5), so the icons are drawn over it.
    pub demo_button_under_icons: bool,
    /// Demo: the icons go below the panel (z -10), so the panel refracts them.
    pub demo_icons_under_panel: bool,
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
            scheme_mode: SchemeMode::Auto,
            layers_demo: false,
            demo_glass_button: true,
            demo_button_under_icons: false,
            demo_icons_under_panel: false,
        }
    }
}

impl Settings {
    /// The parameters the renderer gets: the blur checkbox wins over Appearance.
    pub fn effective_glass(&self) -> GlassParams {
        let mut p = self.glass.clone();
        if !self.blur_enabled {
            p.blur_scale = 0.0;
        }
        p
    }

    pub fn ref_params(&self) -> RefParams {
        let g = &self.glass;
        let shape =
            RefParams::for_glass(g.size_px, g.corner_radius_px, g.resolve().lens_depth_px);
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

    /// Azimuth of the light in degrees, clockwise on screen from "right" (0 = right, 90 =
    /// down, 180 = left, 270 = up). The shader only uses the screen-plane part of
    /// `light_dir`, so there is no elevation.
    pub fn light_azimuth(&self) -> f32 {
        let [x, y, _] = self.glass.light_dir;
        y.atan2(x).to_degrees().rem_euclid(360.0)
    }

    /// Turns the light to `az` degrees; the unused z component stays as it was.
    pub fn set_light_azimuth(&mut self, az: f32) {
        let az = az.to_radians();
        self.glass.light_dir = [az.cos(), az.sin(), self.glass.light_dir[2]];
    }
}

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

/// Version 2 is the macOS 27 look (Appearance, scheme mode, new edge parameters). Version 1
/// files still load: their removed keys are ignored, the keys listed in `CHANGED_IN_V2` are
/// ignored too, and missing keys take the defaults.
const FILE_VERSION: i64 = 2;

/// Keys that exist in both versions but mean something else in version 2, so a version 1 value
/// must not be applied: `rim_width_px` was the width (0.5 to 24 px) of the old rim gradient and
/// is the Gaussian width of the hairline now (0.5 to 6 px, default 1.6; a v1 default of 4 would
/// thicken it); `fresnel` was the gain of the old lit-edge boost (default 0.1) and is the
/// overall brightening now (default 0); `dispersion` was the old red/blue spread factor
/// (default 0.002) and is the spread driven by the lens normal now (default 0).
///
/// Checked against the version 1 table and found to keep their meaning, so they still load:
/// `size_w_px`, `size_h_px`, `corner_radius_px`, `margin_px` (a minimum now, same default),
/// `lens_height_px` (same role and default), `f0` (same role and default),
/// `light_azimuth_deg` (the elevation key it came with is gone) and every `ref_*` key (the
/// reference shader did not change).
const CHANGED_IN_V2: &[&str] = &["rim_width_px", "fresnel", "dispersion"];

/// The version of a settings file: the `version` key, or the current one when it has none (a
/// hand-written partial file). Files this tool wrote always have it.
fn file_version(obj: &Map<String, Value>) -> Result<i64, String> {
    match obj.get("version") {
        None => Ok(FILE_VERSION),
        Some(v) => v
            .as_i64()
            .ok_or_else(|| "settings.json: version must be a whole number".to_string()),
    }
}

/// The keys of an older file that are present but not applied (their meaning changed).
fn ignored_keys(obj: &Map<String, Value>, version: i64) -> Vec<&'static str> {
    if version >= 2 {
        return Vec::new();
    }
    CHANGED_IN_V2
        .iter()
        .copied()
        .filter(|k| obj.contains_key(*k))
        .collect()
}

/// Stable key order: the table order, then the switches.
pub fn to_json(s: &Settings) -> String {
    let mut map = Map::new();
    map.insert("version".into(), Value::from(FILE_VERSION));
    for f in FIELDS {
        map.insert(f.key.into(), number((f.get)(s), f.integer));
    }
    map.insert("blur_enabled".into(), Value::Bool(s.blur_enabled));
    map.insert("scheme_mode".into(), Value::from(s.scheme_mode.name()));
    map.insert("reference_shader".into(), Value::Bool(s.use_reference));
    map.insert("show_draw_rect".into(), Value::Bool(s.glass.debug_rect));
    map.insert("pause_capture".into(), Value::Bool(s.pause_capture));
    map.insert(
        "auto_refresh_on_drop".into(),
        Value::Bool(s.auto_refresh_on_drop),
    );
    map.insert("layers_demo".into(), Value::Bool(s.layers_demo));
    map.insert("demo_glass_button".into(), Value::Bool(s.demo_glass_button));
    map.insert(
        "demo_button_under_icons".into(),
        Value::Bool(s.demo_button_under_icons),
    );
    map.insert(
        "demo_icons_under_panel".into(),
        Value::Bool(s.demo_icons_under_panel),
    );
    map.insert("test_card".into(), Value::from(s.card.name()));
    let mut text = serde_json::to_string_pretty(&Value::Object(map)).unwrap_or_default();
    text.push('\n');
    text
}

/// Keys that are missing keep `base`; unknown keys are ignored. A version 1 file skips the keys
/// whose meaning changed (`CHANGED_IN_V2`). Every number is clamped to the range of its table
/// row, so a hand-edited or old value cannot put the shader outside what the sliders allow.
pub fn from_json(text: &str, base: &Settings) -> Result<Settings, String> {
    let value: Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
    let obj = value
        .as_object()
        .ok_or("settings.json: expected an object")?;
    let version = file_version(obj)?;
    let skipped = ignored_keys(obj, version);
    let mut s = base.clone();
    for f in FIELDS {
        if skipped.contains(&f.key) {
            continue;
        }
        if let Some(v) = obj.get(f.key) {
            let n = v
                .as_f64()
                .ok_or_else(|| format!("settings.json: {} must be a number", f.key))?;
            let n = n.clamp(f64::from(f.min), f64::from(f.max));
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
    flag("reference_shader", &mut s.use_reference)?;
    flag("show_draw_rect", &mut s.glass.debug_rect)?;
    flag("pause_capture", &mut s.pause_capture)?;
    flag("auto_refresh_on_drop", &mut s.auto_refresh_on_drop)?;
    flag("layers_demo", &mut s.layers_demo)?;
    flag("demo_glass_button", &mut s.demo_glass_button)?;
    flag("demo_button_under_icons", &mut s.demo_button_under_icons)?;
    flag("demo_icons_under_panel", &mut s.demo_icons_under_panel)?;
    if s.layers_demo {
        // The demo has its own draw path; the reference shader cannot run with it.
        s.use_reference = false;
    }
    if let Some(v) = obj.get("test_card") {
        s.card = v
            .as_str()
            .and_then(Card::from_name)
            .ok_or("settings.json: test_card must be \"off\", \"dark\" or \"light\"")?;
    }
    if let Some(v) = obj.get("scheme_mode") {
        s.scheme_mode = v
            .as_str()
            .and_then(SchemeMode::from_name)
            .ok_or("settings.json: scheme_mode must be \"auto\", \"light\" or \"dark\"")?;
    }
    Ok(s)
}

pub fn load_file(path: &Path, base: &Settings) -> Result<Settings, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if let Ok(Value::Object(obj)) = serde_json::from_str::<Value>(&text) {
        if let Ok(version) = file_version(&obj) {
            let keys = ignored_keys(&obj, version);
            if !keys.is_empty() {
                outln!(
                    "settings: {} is a version 1 file; kept the defaults for {} (their meaning changed)",
                    path.display(),
                    keys.join(", ")
                );
            }
        }
    }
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
        assert!(text.contains("\"version\": 2,"));
        assert!(text.contains("\"appearance\": 0.5,"));
        assert!(text.contains("\"opacity\": 1.0,"));
        assert!(text.contains("\"scheme_mode\": \"auto\","));
        // The live backdrop is a runtime mode, never a saved setting.
        assert!(!text.contains("live"));
        // Removed keys are gone.
        for removed in ["blur_half_res", "blur_sigma_px", "lens_depth_px", "rim_falloff"] {
            assert!(!text.contains(removed), "{removed}");
        }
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
        assert_eq!(s.glass.lens_depth_rel, 0.24);
        assert_eq!(s.scheme_mode, SchemeMode::Auto);
    }

    #[test]
    fn old_version_one_file_still_loads() {
        let old = r#"{
            "version": 1, "size_w_px": 300, "lens_depth_px": 48, "blur_sigma_px": 2,
            "rim_falloff": 3, "spec_strength": 0.8, "light_elevation_deg": 30,
            "light_azimuth_deg": 225, "blur_enabled": false, "blur_half_res": true,
            "test_card": "light",
            "rim_width_px": 12, "fresnel": 1.4, "dispersion": 0.04,
            "f0": 0.08, "lens_height_px": 60, "margin_px": 6, "ref_fresnel": 0.9
        }"#;
        let defaults = Settings::default();
        let s = from_json(old, &defaults).unwrap();
        assert_eq!(s.glass.size_px[0], 300.0);
        assert!(!s.blur_enabled);
        assert_eq!(s.card, Card::Light);
        assert!((s.light_azimuth() - 225.0).abs() < 1e-3);
        // Keys the old file never had keep the new defaults.
        assert_eq!(s.glass.appearance, 0.5);
        assert_eq!(s.glass.lens_depth_rel, 0.24);
        assert_eq!(s.glass.opacity, 1.0);
        // Keys whose meaning changed (the old rim width, Fresnel gain, dispersion factor) are
        // not applied: the new defaults stay.
        assert_eq!(s.glass.rim_width_px, defaults.glass.rim_width_px);
        assert_eq!(s.glass.fresnel, defaults.glass.fresnel);
        assert_eq!(s.glass.dispersion, defaults.glass.dispersion);
        // Keys that kept their meaning are applied.
        assert_eq!(s.glass.f0, 0.08);
        assert_eq!(s.glass.lens_height_px, 60.0);
        assert_eq!(s.glass.margin_px, 6);
        assert_eq!(s.reference.fresnel, 0.9);
    }

    #[test]
    fn version_two_files_and_files_without_a_version_apply_those_keys() {
        for head in ["\"version\": 2,", "\"version\": 3,", ""] {
            let text = format!("{{ {head} \"rim_width_px\": 3.0, \"fresnel\": 0.5, \"dispersion\": 0.01 }}");
            let s = from_json(&text, &Settings::default()).unwrap();
            assert_eq!(s.glass.rim_width_px, 3.0, "{head}");
            assert_eq!(s.glass.fresnel, 0.5, "{head}");
            assert!((s.glass.dispersion - 0.01).abs() < 1e-7, "{head}");
        }
        assert!(from_json("{ \"version\": \"one\" }", &Settings::default()).is_err());
        // Every key the skip list names is a real table key.
        for k in CHANGED_IN_V2 {
            assert!(FIELDS.iter().any(|f| f.key == *k), "{k}");
        }
        assert_eq!(
            ignored_keys(
                serde_json::from_str::<Value>("{ \"fresnel\": 1, \"f0\": 0.1 }")
                    .unwrap()
                    .as_object()
                    .unwrap(),
                1
            ),
            vec!["fresnel"]
        );
    }

    #[test]
    fn loaded_numbers_are_clamped_to_their_table_range() {
        let s = from_json(
            r#"{ "rim_width_px": 99, "size_w_px": 99999, "size_h_px": -5, "opacity": -3,
                 "margin_px": 500, "appearance": 7, "blur_scale": -1, "light_azimuth_deg": -50 }"#,
            &Settings::default(),
        )
        .unwrap();
        assert_eq!(s.glass.rim_width_px, 6.0);
        assert_eq!(s.glass.size_px, [1200.0, 24.0]);
        assert_eq!(s.glass.opacity, 0.0);
        assert_eq!(s.glass.margin_px, 16);
        assert_eq!(s.glass.appearance, 1.0);
        assert_eq!(s.glass.blur_scale, 0.0);
        // -50 degrees clamps to 0: the light points right.
        assert!((s.glass.light_dir[0] - 1.0).abs() < 1e-6 && s.glass.light_dir[1].abs() < 1e-6);
        // Whatever a field is, a value far out of range loads inside its range.
        for f in FIELDS {
            for wild in [f64::from(f.max) * 10.0 + 1000.0, f64::from(f.min) * 10.0 - 1000.0] {
                let text = format!("{{ \"{}\": {wild} }}", f.key);
                let s = from_json(&text, &Settings::default()).unwrap();
                let v = (f.get)(&s);
                assert!(
                    v >= f.min - 1e-4 && v <= f.max + 1e-4,
                    "{} = {v} outside [{}, {}]",
                    f.key,
                    f.min,
                    f.max
                );
            }
        }
    }

    #[test]
    fn bad_values_are_errors() {
        assert!(from_json("{ \"f0\": \"x\" }", &Settings::default()).is_err());
        assert!(from_json("{ \"test_card\": \"pink\" }", &Settings::default()).is_err());
        assert!(from_json("{ \"scheme_mode\": \"blue\" }", &Settings::default()).is_err());
        assert!(from_json("[1]", &Settings::default()).is_err());
    }

    #[test]
    fn scheme_mode_round_trips() {
        for mode in SchemeMode::ALL {
            let s = Settings {
                scheme_mode: mode,
                ..Settings::default()
            };
            let back = from_json(&to_json(&s), &Settings::default()).unwrap();
            assert_eq!(back.scheme_mode, mode);
        }
    }

    #[test]
    fn demo_keys_round_trip_and_sit_before_test_card() {
        let defaults = Settings::default();
        assert!(!defaults.layers_demo && defaults.demo_glass_button);
        let s = Settings {
            layers_demo: true,
            demo_glass_button: false,
            demo_button_under_icons: true,
            demo_icons_under_panel: true,
            ..Settings::default()
        };
        let text = to_json(&s);
        let keys: Vec<&str> = text
            .lines()
            .filter_map(|l| l.trim().split('"').nth(1))
            .collect();
        let at = |k: &str| keys.iter().position(|x| *x == k).unwrap();
        for key in [
            "layers_demo",
            "demo_glass_button",
            "demo_button_under_icons",
            "demo_icons_under_panel",
        ] {
            assert!(at(key) < at("test_card"), "{key}");
        }
        assert_eq!(*keys.last().unwrap(), "test_card");
        let back = from_json(&text, &Settings::default()).unwrap();
        assert!(back.layers_demo && !back.demo_glass_button);
        assert!(back.demo_button_under_icons && back.demo_icons_under_panel);
        // An old file without the keys keeps the defaults.
        let old = from_json("{ \"version\": 2 }", &Settings::default()).unwrap();
        assert!(!old.layers_demo && old.demo_glass_button);
    }

    #[test]
    fn the_demo_and_the_reference_shader_exclude_each_other() {
        let s = from_json(
            "{ \"layers_demo\": true, \"reference_shader\": true }",
            &Settings::default(),
        )
        .unwrap();
        assert!(s.layers_demo && !s.use_reference);
        let s = from_json("{ \"reference_shader\": true }", &Settings::default()).unwrap();
        assert!(s.use_reference);
    }

    #[test]
    fn light_angles_round_trip() {
        let mut s = Settings::default();
        let az = s.light_azimuth();
        assert!((az - 270.0).abs() < 1e-3);
        let before = s.glass.light_dir;
        s.set_light_azimuth(az);
        // Only xy is used by the shader: the direction survives, z is left alone.
        let len = before[0].hypot(before[1]);
        for i in 0..2 {
            assert!((s.glass.light_dir[i] - before[i] / len).abs() < 1e-5);
        }
        assert_eq!(s.glass.light_dir[2], before[2]);
        s.set_light_azimuth(90.0);
        assert!((s.glass.light_dir[1] - 1.0).abs() < 1e-6);
    }

    #[test]
    fn resolve_gives_the_slider_points() {
        // 400x160 glass: sigma 1.5 / 3 / 40 px at appearance 0 / 0.5 / 1.
        let sigma_at = |appearance: f32| {
            let mut s = Settings::default();
            s.glass.appearance = appearance;
            s.effective_glass().resolve().sigma_px
        };
        for (appearance, want) in [(0.0, 1.5), (0.5, 3.0), (1.0, 40.0)] {
            let got = sigma_at(appearance);
            assert!((got - want).abs() < 1e-3, "appearance {appearance}: {got}");
        }
    }

    #[test]
    fn blur_checkbox_turns_the_blur_off() {
        let mut s = Settings::default();
        assert!(s.effective_glass().resolve().blurs());
        s.blur_enabled = false;
        assert!(!s.effective_glass().resolve().blurs());
        assert_eq!(s.effective_glass().resolve().blur_reach_px(), 0);
    }
}

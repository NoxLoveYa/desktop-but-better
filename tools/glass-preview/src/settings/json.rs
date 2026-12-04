//! `settings.json`: stable key order, versioned, every number clamped to its table row.

use std::path::Path;

use serde_json::{Map, Value};

use super::{Card, SchemeMode, Settings, FIELDS};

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
pub(super) const CHANGED_IN_V2: &[&str] = &["rim_width_px", "fresnel", "dispersion"];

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
pub(super) fn ignored_keys(obj: &Map<String, Value>, version: i64) -> Vec<&'static str> {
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

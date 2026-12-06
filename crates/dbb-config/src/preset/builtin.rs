//! The built-in presets (`docs/settings-presets.md` 2.7): defined as JSON in the format of 2.3, read-only, always first.

use super::{import_json, Preset};

/// Name and JSON of each built-in preset, in list order.
const BUILTINS: [(&str, &str); 3] = [
    (
        "Default",
        r#"{"dbb_preset":1,"name":"Default","settings":{}}"#,
    ),
    (
        "Clear glass",
        r#"{"dbb_preset":1,"name":"Clear glass","settings":{
            "glass":{"appearance":0,"blur":0.5,"edge_dark":0.35,"refraction":1.3},
            "top_bar":{"background":true,"background_opacity":40},
            "dock":{"indicator_style":"dot"}}}"#,
    ),
    (
        "Minimal",
        r#"{"dbb_preset":1,"name":"Minimal","settings":{
            "glass":{"appearance":0.75,"edge_dark":0.2},
            "top_bar":{"window_title":false},
            "clock":{"date_format":"none"},
            "dock":{"hover_effect":"none","label":false,"bounce":false,"indicator_style":"dot"}}}"#,
    ),
];

/// The built-in presets, in list order.
pub fn all() -> Vec<Preset> {
    BUILTINS
        .iter()
        .filter_map(|(_, json)| import_json(json).ok().map(|i| i.preset))
        .collect()
}

/// The JSON text of each built-in preset, with its name.
pub fn sources() -> &'static [(&'static str, &'static str)] {
    &BUILTINS
}

/// Whether `name` is the name of a built-in preset (ignoring case and the space around it). Such a name cannot be
/// saved over, renamed to or deleted.
pub fn is_builtin_name(name: &str) -> bool {
    let name = name.trim();
    BUILTINS.iter().any(|(n, _)| n.eq_ignore_ascii_case(name))
}

#[cfg(test)]
mod tests;

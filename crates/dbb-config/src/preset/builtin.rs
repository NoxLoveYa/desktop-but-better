//! The built-in presets (`docs/settings-presets.md` 2.7): defined as JSON in the format of 2.3, read-only, always first.

use super::{capture, import_json, Preset};

/// The name of the first built-in. Its settings are the release defaults (`crate::release_defaults`), not JSON.
const DEFAULT_NAME: &str = "Default";

/// Name and JSON of each built-in preset after "Default", in list order. They list only what differs from the code
/// defaults.
const BUILTINS: [(&str, &str); 2] = [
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

/// The built-in presets, in list order. "Default" holds the preset keys of the release defaults.
pub fn all() -> Vec<Preset> {
    let default = capture(&crate::release_defaults(), DEFAULT_NAME);
    std::iter::once(default)
        .chain(
            BUILTINS
                .iter()
                .filter_map(|(_, json)| import_json(json).ok().map(|i| i.preset)),
        )
        .collect()
}

/// The JSON text of each built-in preset after "Default", with its name.
pub fn sources() -> &'static [(&'static str, &'static str)] {
    &BUILTINS
}

/// Whether `name` is the name of a built-in preset (ignoring case and the space around it). Such a name cannot be
/// saved over, renamed to or deleted.
pub fn is_builtin_name(name: &str) -> bool {
    let name = name.trim();
    DEFAULT_NAME.eq_ignore_ascii_case(name)
        || BUILTINS.iter().any(|(n, _)| n.eq_ignore_ascii_case(name))
}

#[cfg(test)]
mod tests;

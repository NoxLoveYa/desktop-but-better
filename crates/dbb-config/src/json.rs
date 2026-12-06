//! Hand-mapped JSON (the `serde_json::Value` pattern of glass-preview's `settings/json.rs`): nothing here can fail
//! on a bad value, only on text that is not a JSON object.

use std::collections::BTreeMap;

use serde_json::{json, Map, Value};

use crate::store::Error;
use crate::{
    range, Choice, Clock, Dock, Glass, ItemBackground, Num, Pin, Settings, TopBar, TrayExpanded,
    FILE_VERSION,
};

type Obj = Map<String, Value>;

/// The key of a per-monitor object that holds the value of the monitors without an entry.
const ALL_MONITORS: &str = "*";

/// The result of reading a file: the settings, plus one line per value that was replaced or clamped.
#[derive(Clone, Debug, PartialEq)]
pub struct Parsed {
    pub settings: Settings,
    pub warnings: Vec<String>,
}

/// Reads one JSON object (the root or one section) and collects the warnings.
struct Reader<'a> {
    map: Option<&'a Obj>,
    /// `"dock"`, or `""` for the root.
    section: &'static str,
    warnings: &'a mut Vec<String>,
}

impl<'a> Reader<'a> {
    fn root(map: &'a Obj, warnings: &'a mut Vec<String>) -> Self {
        Self {
            map: Some(map),
            section: "",
            warnings,
        }
    }

    fn section(root: &'a Obj, section: &'static str, warnings: &'a mut Vec<String>) -> Self {
        let map = match root.get(section) {
            None => None,
            Some(Value::Object(m)) => Some(m),
            Some(_) => {
                warnings.push(format!("{section}: expected an object, using the defaults"));
                None
            }
        };
        Self {
            map,
            section,
            warnings,
        }
    }

    fn full(&self, key: &str) -> String {
        if self.section.is_empty() {
            key.to_string()
        } else {
            format!("{}.{key}", self.section)
        }
    }

    fn get(&self, key: &str) -> Option<&'a Value> {
        self.map.and_then(|m| m.get(key))
    }

    fn bad(&mut self, key: &str, expected: &str) {
        let name = self.full(key);
        self.warnings
            .push(format!("{name}: expected {expected}, using the default"));
    }

    fn flag(&mut self, key: &str, default: bool) -> bool {
        match self.get(key) {
            None => default,
            Some(Value::Bool(b)) => *b,
            Some(_) => {
                self.bad(key, "true or false");
                default
            }
        }
    }

    /// A bool (the default of every monitor, the form of a file from before the per-monitor state) or an object of flags
    /// keyed by device name, with `"*"` for the monitors that are not listed. An entry of another kind is dropped.
    fn per_monitor(&mut self, key: &str) -> TrayExpanded {
        match self.get(key) {
            None => TrayExpanded::default(),
            Some(Value::Bool(b)) => TrayExpanded {
                default: *b,
                ..TrayExpanded::default()
            },
            Some(Value::Object(m)) => {
                let mut out = TrayExpanded::default();
                for (device, v) in m {
                    match (device.as_str(), v) {
                        (ALL_MONITORS, Value::Bool(b)) => out.default = *b,
                        (_, Value::Bool(b)) => {
                            out.monitors.insert(device.clone(), *b);
                        }
                        _ => {
                            let name = format!("{}.{device}", self.full(key));
                            self.warnings
                                .push(format!("{name}: expected true or false, entry dropped"));
                        }
                    }
                }
                // An entry that repeats the default says nothing.
                out.monitors.retain(|_, v| *v != out.default);
                out
            }
            Some(_) => {
                self.bad(key, "true, false or an object of flags per monitor");
                TrayExpanded::default()
            }
        }
    }

    fn num(&mut self, key: &str, r: &Num) -> f64 {
        match self.get(key) {
            None => r.default,
            Some(v) => match v.as_f64() {
                Some(n) if n.is_finite() => {
                    let c = n.clamp(r.min, r.max);
                    if c != n {
                        let name = self.full(key);
                        self.warnings.push(format!(
                            "{name}: {n} is outside {}..{}, clamped to {c}",
                            r.min, r.max
                        ));
                    }
                    c
                }
                _ => {
                    self.bad(key, "a number");
                    r.default
                }
            },
        }
    }

    fn px(&mut self, key: &str, r: &Num) -> u32 {
        self.num(key, r).round() as u32
    }

    fn float(&mut self, key: &str, r: &Num) -> f32 {
        self.num(key, r) as f32
    }

    fn choice<C: Choice>(&mut self, key: &str) -> C {
        match self.get(key) {
            None => C::default(),
            Some(v) => match v.as_str().and_then(C::from_name) {
                Some(c) => c,
                None => {
                    let expected = format!("one of {}", C::NAMES.join(", "));
                    self.bad(key, &expected);
                    C::default()
                }
            },
        }
    }

    /// A non-empty string.
    fn text(&mut self, key: &str, default: &str) -> String {
        match self.get(key) {
            None => default.to_string(),
            Some(Value::String(s)) if !s.is_empty() => s.clone(),
            Some(_) => {
                self.bad(key, "a non-empty string");
                default.to_string()
            }
        }
    }

    fn pins(&mut self, key: &str) -> Vec<Pin> {
        let list = match self.get(key) {
            None => return Vec::new(),
            Some(Value::Array(list)) => list,
            Some(_) => {
                self.bad(key, "a list");
                return Vec::new();
            }
        };
        let mut out = Vec::new();
        for (i, item) in list.iter().enumerate() {
            let field = |k: &str| match item.get(k) {
                Some(Value::String(s)) if !s.is_empty() => Some(s.clone()),
                _ => None,
            };
            let pin = Pin {
                aumid: field("aumid"),
                path: field("path"),
                args: field("args"),
                name: field("name"),
            };
            if pin.aumid.is_none() && pin.path.is_none() {
                let name = self.full(key);
                self.warnings.push(format!(
                    "{name}[{i}]: needs an \"aumid\" or a \"path\", entry dropped"
                ));
            } else {
                out.push(pin);
            }
        }
        out
    }

    /// A list of non-empty strings; other items are dropped.
    fn strings(&mut self, key: &str) -> Vec<String> {
        match self.get(key) {
            None => Vec::new(),
            Some(Value::Array(list)) => list
                .iter()
                .filter_map(|v| v.as_str().filter(|s| !s.is_empty()).map(str::to_string))
                .collect(),
            Some(_) => {
                self.bad(key, "a list");
                Vec::new()
            }
        }
    }
}

/// `top_bar.item_background`: an object of flags, all off when missing.
fn item_background(root: &Obj, warnings: &mut Vec<String>) -> ItemBackground {
    let d = ItemBackground::default();
    let map = match root
        .get("top_bar")
        .and_then(Value::as_object)
        .and_then(|t| t.get("item_background"))
    {
        None => None,
        Some(Value::Object(m)) => Some(m),
        Some(_) => {
            warnings.push(
                "top_bar.item_background: expected an object, using the defaults".to_string(),
            );
            None
        }
    };
    let mut r = Reader {
        map,
        section: "top_bar.item_background",
        warnings,
    };
    ItemBackground {
        windows: r.flag("windows", d.windows),
        app: r.flag("app", d.app),
        clock: r.flag("clock", d.clock),
        tray: r.flag("tray", d.tray),
        volume: r.flag("volume", d.volume),
        network: r.flag("network", d.network),
        battery: r.flag("battery", d.battery),
        bell: r.flag("bell", d.bell),
    }
}

/// Parses the text of `settings.json`. Unknown keys are ignored, missing keys take their default, a bad value takes
/// its default (a number outside its range is clamped); each of those adds a line to `warnings`. Only text that is
/// not a JSON object is an error.
pub fn parse(text: &str) -> Result<Parsed, Error> {
    let value: Value = serde_json::from_str(text).map_err(|e| Error::Json(e.to_string()))?;
    let Value::Object(root) = &value else {
        return Err(Error::NotObject);
    };
    let mut w = Vec::new();

    let mut r = Reader::section(root, "glass", &mut w);
    let glass = Glass {
        mode: r.choice("mode"),
        appearance: r.float("appearance", &range::GLASS_APPEARANCE),
        scheme: r.choice("scheme"),
        opacity: r.float("opacity", &range::GLASS_OPACITY),
        edge_dark: r.float("edge_dark", &range::GLASS_EDGE_DARK),
    };

    // Before `top_bar.scale` and `dock.scale` there was one `ui.scale`: a file that has it and no `top_bar.scale`
    // keeps that size for the top bar (the dock takes its own default).
    let mut r = Reader::section(root, "ui", &mut w);
    let legacy = r
        .get("scale")
        .is_some()
        .then(|| r.float("scale", &range::TOP_BAR_SCALE));

    let d = TopBar::default();
    let mut r = Reader::section(root, "top_bar", &mut w);
    let top_bar = TopBar {
        enabled: r.flag("enabled", d.enabled),
        scale: r.float(
            "scale",
            &Num {
                default: legacy.map_or(f64::from(d.scale), f64::from),
                ..range::TOP_BAR_SCALE
            },
        ),
        height_px: r.px("height_px", &range::TOP_BAR_HEIGHT_PX),
        window_title: r.flag("window_title", d.window_title),
        notification_icon: r.flag("notification_icon", d.notification_icon),
        volume: r.flag("volume", d.volume),
        network: r.flag("network", d.network),
        battery: r.flag("battery", d.battery),
        tray: r.flag("tray", d.tray),
        tray_expanded: r.per_monitor("tray_expanded"),
        background: r.flag("background", d.background),
        background_opacity: r.px("background_opacity", &range::TOP_BAR_BACKGROUND_OPACITY),
        item_background: ItemBackground::default(),
    };
    let top_bar = TopBar {
        item_background: item_background(root, &mut w),
        ..top_bar
    };

    let d = Dock::default();
    let mut r = Reader::section(root, "dock", &mut w);
    let dock = Dock {
        enabled: r.flag("enabled", d.enabled),
        scale: r.float("scale", &range::DOCK_SCALE),
        height_px: r.px("height_px", &range::DOCK_HEIGHT_PX),
        icon_px: r.px("icon_px", &range::DOCK_ICON_PX),
        gap_px: r.px("gap_px", &range::DOCK_GAP_PX),
        padding_px: r.px("padding_px", &range::DOCK_PADDING_PX),
        bottom_gap_px: r.px("bottom_gap_px", &range::DOCK_BOTTOM_GAP_PX),
        space: r.choice("space"),
        monitor: r.choice("monitor"),
        hover_effect: r.choice("hover_effect"),
        magnification: r.float("magnification", &range::DOCK_MAGNIFICATION),
        label: r.flag("label", d.label),
        label_weight: r.choice("label_weight"),
        label_px: r.px("label_px", &range::DOCK_LABEL_PX),
        label_shadow: r.flag("label_shadow", d.label_shadow),
        label_style: r.choice("label_style"),
        label_offset_px: r.px("label_offset_px", &range::DOCK_LABEL_OFFSET_PX),
        show_running: r.flag("show_running", d.show_running),
        start_button: r.flag("start_button", d.start_button),
        pinned: r.pins("pinned"),
        pins_imported: r.flag("pins_imported", d.pins_imported),
        windows_pins: r.strings("windows_pins"),
        unpinned: r.strings("unpinned"),
    };

    let d = Clock::default();
    let mut r = Reader::section(root, "clock", &mut w);
    let clock = Clock {
        format: r.text("format", &d.format),
        seconds: r.flag("seconds", d.seconds),
    };

    let mut r = Reader::root(root, &mut w);
    let monitors = r.choice("monitors");
    let start_at_signin = r.flag("start_at_signin", false);

    let settings = Settings {
        glass,
        top_bar,
        dock,
        clock,
        monitors,
        start_at_signin,
    };
    for line in &w {
        log::warn!("settings.json: {line}");
    }
    Ok(Parsed {
        settings,
        warnings: w,
    })
}

/// Five decimals, so the file shows `0.25`, not `0.25000000298`, and a value does not drift on a round trip.
fn float(v: f32) -> Value {
    let rounded = (f64::from(v) * 1e5).round() / 1e5;
    serde_json::Number::from_f64(rounded).map_or(Value::Null, Value::Number)
}

fn pin_value(p: &Pin) -> Value {
    let mut m = Obj::new();
    for (k, v) in [
        ("aumid", &p.aumid),
        ("path", &p.path),
        ("args", &p.args),
        ("name", &p.name),
    ] {
        if let Some(s) = v {
            m.insert(k.into(), Value::String(s.clone()));
        }
    }
    Value::Object(m)
}

/// `top_bar.tray_expanded` as the file shows it: one bool while no monitor has an entry of its own (the form that older
/// versions read and write), else an object.
fn tray_expanded_value(t: &TrayExpanded) -> Value {
    if t.monitors.is_empty() {
        return Value::Bool(t.default);
    }
    let mut m = Obj::new();
    if t.default {
        m.insert(ALL_MONITORS.into(), Value::Bool(true));
    }
    for (device, on) in &t.monitors {
        m.insert(device.clone(), Value::Bool(*on));
    }
    Value::Object(m)
}

/// The whole settings as a nested JSON object, every key present, in table order.
pub fn to_value(s: &Settings) -> Value {
    json!({
        "version": FILE_VERSION,
        "glass": {
            "mode": s.glass.mode.name(),
            "appearance": float(s.glass.appearance),
            "scheme": s.glass.scheme.name(),
            "opacity": float(s.glass.opacity),
            "edge_dark": float(s.glass.edge_dark),
        },
        "top_bar": {
            "enabled": s.top_bar.enabled,
            "scale": float(s.top_bar.scale),
            "height_px": s.top_bar.height_px,
            "window_title": s.top_bar.window_title,
            "notification_icon": s.top_bar.notification_icon,
            "volume": s.top_bar.volume,
            "network": s.top_bar.network,
            "battery": s.top_bar.battery,
            "tray": s.top_bar.tray,
            "tray_expanded": tray_expanded_value(&s.top_bar.tray_expanded),
            "background": s.top_bar.background,
            "background_opacity": s.top_bar.background_opacity,
            "item_background": {
                "windows": s.top_bar.item_background.windows,
                "app": s.top_bar.item_background.app,
                "clock": s.top_bar.item_background.clock,
                "tray": s.top_bar.item_background.tray,
                "volume": s.top_bar.item_background.volume,
                "network": s.top_bar.item_background.network,
                "battery": s.top_bar.item_background.battery,
                "bell": s.top_bar.item_background.bell,
            },
        },
        "dock": {
            "enabled": s.dock.enabled,
            "scale": float(s.dock.scale),
            "height_px": s.dock.height_px,
            "icon_px": s.dock.icon_px,
            "gap_px": s.dock.gap_px,
            "padding_px": s.dock.padding_px,
            "bottom_gap_px": s.dock.bottom_gap_px,
            "space": s.dock.space.name(),
            "monitor": s.dock.monitor.name(),
            "hover_effect": s.dock.hover_effect.name(),
            "magnification": float(s.dock.magnification),
            "label": s.dock.label,
            "label_weight": s.dock.label_weight.name(),
            "label_px": s.dock.label_px,
            "label_shadow": s.dock.label_shadow,
            "label_style": s.dock.label_style.name(),
            "label_offset_px": s.dock.label_offset_px,
            "show_running": s.dock.show_running,
            "start_button": s.dock.start_button,
            "pinned": s.dock.pinned.iter().map(pin_value).collect::<Vec<_>>(),
            "pins_imported": s.dock.pins_imported,
            "windows_pins": s.dock.windows_pins,
            "unpinned": s.dock.unpinned,
        },
        "clock": {
            "format": s.clock.format,
            "seconds": s.clock.seconds,
        },
        "monitors": s.monitors.name(),
        "start_at_signin": s.start_at_signin,
    })
}

/// `to_value` as pretty text with a final newline.
pub fn to_json(s: &Settings) -> String {
    let mut text = serde_json::to_string_pretty(&to_value(s)).unwrap_or_default();
    text.push('\n');
    text
}

/// Writes the keys that differ between `old` and `new` into `root` (a dotted key such as `dock.icon_px` makes its
/// section when it is missing). Every other key of `root` stays as it is: keys the settings have at their default
/// are not added, and keys this version does not know (or a newer one wrote) are kept.
pub(crate) fn apply_changes(root: &mut Obj, old: &Settings, new: &Settings) {
    let (mut a, mut b) = (BTreeMap::new(), BTreeMap::new());
    flatten("", &to_value(old), &mut a);
    flatten("", &to_value(new), &mut b);
    for (key, value) in b.into_iter().filter(|(k, v)| a.get(k) != Some(v)) {
        let mut parts: Vec<&str> = key.split('.').collect();
        let leaf = parts.pop().unwrap_or_default();
        let mut at = &mut *root;
        for part in parts {
            let entry = at
                .entry(part.to_string())
                .or_insert_with(|| Value::Object(Obj::new()));
            if !entry.is_object() {
                *entry = Value::Object(Obj::new());
            }
            let Value::Object(next) = entry else {
                unreachable!("made an object just above")
            };
            at = next;
        }
        at.insert(leaf.to_string(), value);
    }
}

/// Keys whose object is one value: its own keys are device names (`\\.\DISPLAY1`, with dots), not settings keys.
const LEAF_OBJECTS: [&str; 1] = ["top_bar.tray_expanded"];

fn flatten(prefix: &str, v: &Value, out: &mut BTreeMap<String, Value>) {
    match v {
        Value::Object(m) if !LEAF_OBJECTS.contains(&prefix) => {
            for (k, v) in m {
                let key = if prefix.is_empty() {
                    k.clone()
                } else {
                    format!("{prefix}.{k}")
                };
                flatten(&key, v, out);
            }
        }
        other => {
            out.insert(prefix.to_string(), other.clone());
        }
    }
}

/// The dotted keys (`"dock.icon_px"`, `"dock.pinned"`) whose value differs between two settings, sorted. This is
/// "apply the difference" of 7.1: the shell re-reads the file on a notification and acts on these keys only.
pub fn changed_keys(old: &Settings, new: &Settings) -> Vec<String> {
    let (mut a, mut b) = (BTreeMap::new(), BTreeMap::new());
    flatten("", &to_value(old), &mut a);
    flatten("", &to_value(new), &mut b);
    b.iter()
        .filter(|(k, v)| a.get(*k) != Some(*v))
        .map(|(k, _)| k.clone())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        DockMonitor, DockSpace, GlassMode, HoverEffect, LabelStyle, LabelWeight, Monitors, Scheme,
    };

    fn pin(aumid: Option<&str>, path: Option<&str>) -> Pin {
        Pin {
            aumid: aumid.map(Into::into),
            path: path.map(Into::into),
            ..Pin::default()
        }
    }

    #[test]
    fn defaults_match_the_table() {
        let s = Settings::default();
        assert_eq!(s.glass.mode, GlassMode::Dwm);
        assert_eq!(s.glass.appearance, 0.5);
        assert_eq!(s.glass.scheme, Scheme::Auto);
        assert_eq!(s.glass.opacity, 1.0);
        assert!(
            s.top_bar.enabled
                && s.top_bar.window_title
                && s.top_bar.notification_icon
                && s.top_bar.volume
                && s.top_bar.network
                && s.top_bar.battery
        );
        assert_eq!(s.top_bar.height_px, 37);
        assert!(s.dock.enabled && s.dock.label && s.dock.show_running && !s.dock.pins_imported);
        assert!(!s.dock.start_button, "the Start button is off by default");
        assert_eq!((s.dock.height_px, s.dock.icon_px), (79, 56));
        assert_eq!(
            (s.dock.gap_px, s.dock.padding_px, s.dock.bottom_gap_px),
            (8, 18, 6)
        );
        assert_eq!(s.dock.space, DockSpace::Reserve);
        assert_eq!(s.dock.monitor, DockMonitor::Primary);
        assert_eq!(s.dock.hover_effect, HoverEffect::Magnify);
        assert_eq!(s.dock.magnification, 1.6);
        assert!(s.dock.pinned.is_empty());
        assert_eq!(
            (s.clock.format.as_str(), s.clock.seconds),
            ("system", false)
        );
        assert_eq!(s.monitors, Monitors::All);
        assert!(!s.start_at_signin);
    }

    #[test]
    fn empty_object_gives_defaults_without_warnings() {
        let p = parse("{}").unwrap();
        assert_eq!(p.settings, Settings::default());
        assert!(p.warnings.is_empty());
    }

    #[test]
    fn the_battery_item_is_on_by_default_and_a_file_can_turn_it_off() {
        // A settings file from before the battery item has no key for it: the item is on.
        let old = parse(r#"{"top_bar": {"volume": false}}"#).unwrap();
        assert!(
            old.settings.top_bar.battery && !old.settings.top_bar.volume && old.warnings.is_empty()
        );
        let off = parse(r#"{"top_bar": {"battery": false}}"#).unwrap();
        assert!(!off.settings.top_bar.battery && off.warnings.is_empty());
        assert_eq!(
            parse(&to_json(&off.settings)).unwrap().settings,
            off.settings,
            "round trip"
        );
        assert!(to_json(&off.settings).contains("\"battery\": false"));
        assert_eq!(
            changed_keys(&Settings::default(), &off.settings),
            ["top_bar.battery"]
        );
        let bad = parse(r#"{"top_bar": {"battery": "yes"}}"#).unwrap();
        assert!(
            bad.settings.top_bar.battery && !bad.warnings.is_empty(),
            "a wrong kind keeps the default and warns"
        );
    }

    #[test]
    fn the_tray_host_is_off_by_default_and_a_file_can_turn_it_on() {
        assert!(!Settings::default().top_bar.tray);
        // A file from before the tray host has no key for it: off.
        let old = parse(r#"{"top_bar": {"volume": false}}"#).unwrap();
        assert!(!old.settings.top_bar.tray && old.warnings.is_empty());
        let on = parse(r#"{"top_bar": {"tray": true}}"#).unwrap();
        assert!(on.settings.top_bar.tray && on.warnings.is_empty());
        assert_eq!(
            parse(&to_json(&on.settings)).unwrap().settings,
            on.settings,
            "round trip"
        );
        assert!(to_json(&on.settings).contains("\"tray\": true"));
        assert_eq!(
            changed_keys(&Settings::default(), &on.settings),
            ["top_bar.tray"]
        );
        let bad = parse(r#"{"top_bar": {"tray": 1}}"#).unwrap();
        assert!(
            !bad.settings.top_bar.tray && !bad.warnings.is_empty(),
            "a wrong kind keeps the default and warns"
        );
    }

    #[test]
    fn the_tray_icons_start_collapsed_and_the_state_the_chevron_sets_round_trips() {
        const D1: &str = r"\\.\DISPLAY1";
        const D2: &str = r"\\.\DISPLAY2";
        assert!(!Settings::default().top_bar.tray_expanded.get(D1));
        let old = parse(r#"{"top_bar": {"tray": true}}"#).unwrap();
        assert!(
            !old.settings.top_bar.tray_expanded.get(D1) && old.warnings.is_empty(),
            "a file from before the inline icons: collapsed"
        );
        // The single bool of a file from before the per-monitor state is the default of every monitor.
        let open = parse(r#"{"top_bar": {"tray": true, "tray_expanded": true}}"#).unwrap();
        assert!(
            open.settings.top_bar.tray_expanded.get(D1)
                && open.settings.top_bar.tray_expanded.get(D2)
                && open.warnings.is_empty()
        );
        assert_eq!(
            parse(&to_json(&open.settings)).unwrap().settings,
            open.settings,
            "round trip"
        );
        assert!(
            to_json(&open.settings).contains("\"tray_expanded\": true"),
            "no entry of its own: the old form"
        );
        assert_eq!(
            changed_keys(&old.settings, &open.settings),
            ["top_bar.tray_expanded"]
        );
        let bad = parse(r#"{"top_bar": {"tray_expanded": "yes"}}"#).unwrap();
        assert!(
            !bad.settings.top_bar.tray_expanded.get(D1) && !bad.warnings.is_empty(),
            "a wrong kind keeps the default and warns"
        );
    }

    #[test]
    fn the_tray_state_is_kept_per_monitor_and_a_device_name_with_dots_survives_the_file() {
        const D1: &str = r"\\.\DISPLAY1";
        const D2: &str = r"\\.\DISPLAY2";
        let one = parse(r#"{"top_bar": {"tray_expanded": {"\\\\.\\DISPLAY1": true}}}"#).unwrap();
        assert!(one.warnings.is_empty(), "{:?}", one.warnings);
        let t = &one.settings.top_bar.tray_expanded;
        assert!(
            t.get(D1) && !t.get(D2),
            "only the monitor that has the entry shows its icons"
        );
        assert_eq!(
            parse(&to_json(&one.settings)).unwrap().settings,
            one.settings,
            "round trip"
        );
        assert!(
            to_json(&one.settings).contains(r#""\\\\.\\DISPLAY1": true"#),
            "{}",
            to_json(&one.settings)
        );
        // The default of the old bool and an entry of one monitor that differs from it.
        let mut s = parse(r#"{"top_bar": {"tray_expanded": true}}"#)
            .unwrap()
            .settings;
        s.top_bar.tray_expanded.set(D2, false);
        assert!(s.top_bar.tray_expanded.get(D1) && !s.top_bar.tray_expanded.get(D2));
        assert!(to_json(&s).contains(r#""*": true"#));
        assert_eq!(
            parse(&to_json(&s)).unwrap().settings,
            s,
            "round trip with a default and an entry"
        );
        // The entries are one key for the change report, and a write replaces the whole value (the dots of the device name
        // are never taken for a section).
        assert_eq!(
            changed_keys(&Settings::default(), &one.settings),
            ["top_bar.tray_expanded"]
        );
        let mut root = Obj::new();
        apply_changes(&mut root, &Settings::default(), &one.settings);
        assert_eq!(
            root["top_bar"]["tray_expanded"][D1],
            Value::Bool(true),
            "{root:?}"
        );
        // Setting a monitor back to the default drops its entry.
        let mut t = one.settings.top_bar.tray_expanded.clone();
        t.set(D1, false);
        assert_eq!(t, TrayExpanded::default());
        // A value that is not a flag is dropped with a warning; the others stay.
        let mixed = parse(
            r#"{"top_bar": {"tray_expanded": {"\\\\.\\DISPLAY1": 1, "\\\\.\\DISPLAY2": true}}}"#,
        )
        .unwrap();
        assert!(
            mixed.settings.top_bar.tray_expanded.get(D2)
                && !mixed.settings.top_bar.tray_expanded.get(D1)
        );
        assert_eq!(mixed.warnings.len(), 1);
    }

    #[test]
    fn the_top_bar_background_is_off_at_70_percent_and_a_file_can_set_both() {
        let d = parse("{}").unwrap().settings.top_bar;
        assert!(!d.background && d.background_opacity == 70);
        let on = parse(r#"{"top_bar": {"background": true, "background_opacity": 40}}"#).unwrap();
        assert!(
            on.settings.top_bar.background
                && on.settings.top_bar.background_opacity == 40
                && on.warnings.is_empty()
        );
        assert_eq!(
            parse(&to_json(&on.settings)).unwrap().settings,
            on.settings,
            "round trip"
        );
        let text = to_json(&on.settings);
        assert!(
            text.contains("\"background\": true") && text.contains("\"background_opacity\": 40"),
            "{text}"
        );
        assert_eq!(
            changed_keys(&Settings::default(), &on.settings),
            ["top_bar.background", "top_bar.background_opacity"]
        );
        // Out of range is clamped with a warning; a wrong kind keeps the default.
        let wild =
            parse(r#"{"top_bar": {"background_opacity": 250, "background": "yes"}}"#).unwrap();
        assert_eq!(
            (
                wild.settings.top_bar.background,
                wild.settings.top_bar.background_opacity
            ),
            (false, 100)
        );
        assert_eq!(wild.warnings.len(), 2);
    }

    #[test]
    fn the_element_backgrounds_are_off_by_default_and_each_one_has_its_own_key() {
        let d = parse("{}").unwrap();
        assert_eq!(
            d.settings.top_bar.item_background,
            ItemBackground::default()
        );
        assert!(!d.settings.top_bar.item_background.any() && d.warnings.is_empty());
        let on =
            parse(r#"{"top_bar": {"item_background": {"clock": true, "bell": true}}}"#).unwrap();
        let b = on.settings.top_bar.item_background;
        assert!(
            b.clock
                && b.bell
                && !b.windows
                && !b.app
                && !b.tray
                && !b.volume
                && !b.network
                && !b.battery
                && b.any()
        );
        assert!(on.warnings.is_empty());
        assert_eq!(
            parse(&to_json(&on.settings)).unwrap().settings,
            on.settings,
            "round trip"
        );
        assert!(to_json(&on.settings).contains("\"item_background\""));
        assert_eq!(
            changed_keys(&Settings::default(), &on.settings),
            [
                "top_bar.item_background.bell",
                "top_bar.item_background.clock"
            ]
        );
        // Every key is a flag: a wrong kind keeps the default and warns under its full name; a section that is no object too.
        let bad = parse(r#"{"top_bar": {"item_background": {"windows": "yes"}}}"#).unwrap();
        assert!(!bad.settings.top_bar.item_background.windows);
        assert!(
            bad.warnings
                .iter()
                .any(|w| w.starts_with("top_bar.item_background.windows:")),
            "{:?}",
            bad.warnings
        );
        let not_object = parse(r#"{"top_bar": {"item_background": true}}"#).unwrap();
        assert_eq!(
            not_object.settings.top_bar.item_background,
            ItemBackground::default()
        );
        assert!(not_object
            .warnings
            .iter()
            .any(|w| w.starts_with("top_bar.item_background:")));
    }

    #[test]
    fn dock_monitor_names_are_primary_follow_and_all() {
        for (name, want) in [
            ("primary", DockMonitor::Primary),
            ("follow", DockMonitor::Follow),
            ("all", DockMonitor::All),
        ] {
            let p = parse(&format!(r#"{{"dock": {{"monitor": "{name}"}}}}"#)).unwrap();
            assert_eq!(
                (p.settings.dock.monitor, p.warnings.is_empty()),
                (want, true),
                "{name}"
            );
            assert_eq!(
                parse(&to_json(&p.settings)).unwrap().settings.dock.monitor,
                want,
                "{name} round trip"
            );
        }
        let bad = parse(r#"{"dock": {"monitor": "both"}}"#).unwrap();
        assert_eq!(bad.settings.dock.monitor, DockMonitor::Primary);
        assert!(!bad.warnings.is_empty());
    }

    #[test]
    fn defaults_survive_a_round_trip() {
        let text = to_json(&Settings::default());
        let p = parse(&text).unwrap();
        assert_eq!(p.settings, Settings::default());
        assert!(p.warnings.is_empty());
    }

    #[test]
    fn every_key_survives_a_round_trip() {
        let mut s = Settings::default();
        s.glass.mode = GlassMode::Refraction;
        s.glass.appearance = 0.25;
        s.glass.scheme = Scheme::Dark;
        s.glass.opacity = 0.8;
        s.glass.edge_dark = 0.3;
        s.top_bar = TopBar {
            enabled: false,
            scale: 1.25,
            height_px: 40,
            window_title: false,
            notification_icon: false,
            volume: false,
            network: false,
            battery: false,
            tray: true,
            tray_expanded: TrayExpanded {
                default: true,
                monitors: [(r"\\.\DISPLAY2".to_string(), false)].into_iter().collect(),
            },
            background: true,
            background_opacity: 35,
            item_background: ItemBackground {
                windows: true,
                app: true,
                clock: false,
                tray: true,
                volume: true,
                network: false,
                battery: true,
                bell: true,
            },
        };
        s.dock = Dock {
            enabled: false,
            scale: 0.9,
            height_px: 90,
            icon_px: 64,
            gap_px: 10,
            padding_px: 14,
            bottom_gap_px: 8,
            space: DockSpace::Autohide,
            monitor: DockMonitor::Follow,
            hover_effect: HoverEffect::Lift,
            magnification: 1.8,
            label: false,
            label_weight: LabelWeight::Bold,
            label_px: 16,
            label_shadow: false,
            label_style: LabelStyle::Pill,
            label_offset_px: 9,
            show_running: false,
            start_button: true,
            pinned: vec![
                Pin {
                    aumid: Some("Microsoft.WindowsTerminal_8wekyb3d8bbwe!App".into()),
                    name: Some("Terminal".into()),
                    ..Pin::default()
                },
                Pin {
                    path: Some(r"C:\Program Files\App\app.exe".into()),
                    args: Some("--x \"y\"".into()),
                    ..Pin::default()
                },
            ],
            pins_imported: true,
            windows_pins: vec!["aumid:a!b".into(), r"path:c:\app\app.exe".into()],
            unpinned: vec!["aumid:x.y".into()],
        };
        s.clock = Clock {
            format: "HH:mm".into(),
            seconds: true,
        };
        s.monitors = Monitors::Primary;
        s.start_at_signin = true;
        let p = parse(&to_json(&s)).unwrap();
        assert!(p.warnings.is_empty(), "{:?}", p.warnings);
        assert_eq!(p.settings, s);
    }

    #[test]
    fn floats_print_short_and_do_not_drift() {
        let mut s = Settings::default();
        s.glass.appearance = 0.1;
        s.dock.magnification = 1.3;
        let text = to_json(&s);
        assert!(text.contains("\"appearance\": 0.1,"), "{text}");
        assert!(text.contains("\"magnification\": 1.3,"), "{text}");
        assert_eq!(parse(&text).unwrap().settings, s);
    }

    #[test]
    fn unknown_keys_are_ignored() {
        let p = parse(
            r#"{"future": 1, "dock": {"icon_px": 60, "sparkle": true}, "glass": {"foo": "bar"}}"#,
        )
        .unwrap();
        assert_eq!(p.settings.dock.icon_px, 60);
        assert_eq!(p.settings.glass, Glass::default());
        assert!(p.warnings.is_empty());
    }

    #[test]
    fn bad_values_fall_back_to_the_default_with_a_warning() {
        let p = parse(
            r#"{
                "glass": { "mode": "plasma", "appearance": "high", "scheme": 3 },
                "top_bar": { "enabled": "yes", "height_px": null },
                "dock": { "hover_effect": "spin", "label": 1, "pinned": 5, "icon_px": [] },
                "clock": { "format": "", "seconds": "no" },
                "monitors": "none",
                "start_at_signin": "true"
            }"#,
        )
        .unwrap();
        assert_eq!(p.settings, Settings::default());
        for key in [
            "glass.mode",
            "glass.appearance",
            "glass.scheme",
            "top_bar.enabled",
            "top_bar.height_px",
            "dock.hover_effect",
            "dock.label",
            "dock.pinned",
            "dock.icon_px",
            "clock.format",
            "clock.seconds",
            "monitors",
            "start_at_signin",
        ] {
            assert!(
                p.warnings.iter().any(|w| w.starts_with(&format!("{key}:"))),
                "no warning for {key}: {:?}",
                p.warnings
            );
        }
        assert_eq!(p.warnings.len(), 13);
    }

    #[test]
    fn one_bad_value_does_not_touch_the_others() {
        let p = parse(r#"{"dock": {"icon_px": "big", "height_px": 100, "hover_effect": "grow"}}"#)
            .unwrap();
        assert_eq!(p.settings.dock.icon_px, 56);
        assert_eq!(p.settings.dock.height_px, 100);
        assert_eq!(p.settings.dock.hover_effect, HoverEffect::Grow);
        assert_eq!(p.warnings.len(), 1);
    }

    #[test]
    fn numbers_are_clamped_to_their_range() {
        let p = parse(
            r#"{"glass": {"appearance": 7, "opacity": -1},
                "top_bar": {"height_px": 500},
                "dock": {"icon_px": 1, "height_px": 1000, "magnification": 9.5}}"#,
        )
        .unwrap();
        assert_eq!(p.settings.glass.appearance, 1.0);
        assert_eq!(p.settings.glass.opacity, 0.0);
        assert_eq!(p.settings.top_bar.height_px, 64);
        assert_eq!(p.settings.dock.icon_px, 24);
        assert_eq!(p.settings.dock.height_px, 128);
        assert_eq!(p.settings.dock.magnification, 2.0);
        assert_eq!(p.warnings.len(), 6);
    }

    #[test]
    fn the_scales_default_to_three_quarters_and_three_fifths_and_are_clamped() {
        let d = Settings::default();
        assert_eq!((d.top_bar.scale, d.dock.scale), (0.75, 0.6));
        // A file written before the keys existed (all px keys explicit) reads with the default scales.
        let p =
            parse(r#"{"top_bar": {"height_px": 37}, "dock": {"height_px": 79, "icon_px": 56}}"#)
                .unwrap();
        assert_eq!(
            (p.settings.top_bar.scale, p.settings.dock.scale),
            (0.75, 0.6)
        );
        assert!(p.warnings.is_empty());
        let p = parse(r#"{"top_bar": {"scale": 9}, "dock": {"scale": 0.1}}"#).unwrap();
        assert_eq!(
            (p.settings.top_bar.scale, p.settings.dock.scale),
            (1.5, 0.4)
        );
        assert_eq!(p.warnings.len(), 2);
        let p = parse(r#"{"top_bar": {"scale": "big"}, "dock": {"scale": null}}"#).unwrap();
        assert_eq!(
            (p.settings.top_bar.scale, p.settings.dock.scale),
            (0.75, 0.6)
        );
        assert!(
            p.warnings.iter().any(|w| w.starts_with("top_bar.scale:"))
                && p.warnings.iter().any(|w| w.starts_with("dock.scale:"))
        );
        assert_eq!(
            changed_keys(&d, &parse(r#"{"dock": {"scale": 1}}"#).unwrap().settings),
            ["dock.scale"]
        );
    }

    #[test]
    fn the_old_ui_scale_becomes_the_top_bar_scale_only() {
        let p = parse(r#"{"ui": {"scale": 1.2}}"#).unwrap();
        assert_eq!(
            (p.settings.top_bar.scale, p.settings.dock.scale),
            (1.2, 0.6)
        );
        assert!(p.warnings.is_empty());
        // A top_bar.scale in the file wins over the old key.
        let p = parse(r#"{"ui": {"scale": 1.2}, "top_bar": {"scale": 0.9}}"#).unwrap();
        assert_eq!(p.settings.top_bar.scale, 0.9);
        // The old key is clamped and checked like the new one.
        assert_eq!(
            parse(r#"{"ui": {"scale": 9}}"#)
                .unwrap()
                .settings
                .top_bar
                .scale,
            1.5
        );
        let p = parse(r#"{"ui": {"scale": "big"}}"#).unwrap();
        assert_eq!(p.settings.top_bar.scale, 0.75);
        assert!(p.warnings.iter().any(|w| w.starts_with("ui.scale:")));
    }

    #[test]
    fn the_label_keys_default_to_the_old_look_and_are_parsed() {
        let d = Settings::default().dock;
        assert_eq!(
            (
                d.label_weight,
                d.label_px,
                d.label_shadow,
                d.label_style,
                d.label_offset_px
            ),
            (LabelWeight::Regular, 13, true, LabelStyle::Plain, 4)
        );
        let p = parse(
            r#"{"dock": {"label_weight": "semibold", "label_px": 18, "label_shadow": false, "label_style": "pill", "label_offset_px": 10}}"#,
        )
        .unwrap();
        let d = p.settings.dock;
        assert_eq!(
            (
                d.label_weight,
                d.label_px,
                d.label_shadow,
                d.label_style,
                d.label_offset_px
            ),
            (LabelWeight::Semibold, 18, false, LabelStyle::Pill, 10)
        );
        assert!(p.warnings.is_empty());
        // A number outside the range is clamped; a wrong name or type takes the default.
        let p = parse(r#"{"dock": {"label_px": 99, "label_offset_px": -5}}"#).unwrap();
        assert_eq!(
            (p.settings.dock.label_px, p.settings.dock.label_offset_px),
            (24, 0)
        );
        assert_eq!(p.warnings.len(), 2);
        let p = parse(r#"{"dock": {"label_px": 2}}"#).unwrap();
        assert_eq!(p.settings.dock.label_px, 9);
        let p = parse(r#"{"dock": {"label_weight": "heavy", "label_style": 1, "label_shadow": "no", "label_px": "big"}}"#).unwrap();
        assert_eq!(p.settings.dock, Dock::default());
        assert_eq!(p.warnings.len(), 4);
        assert_eq!(LabelWeight::NAMES, ["regular", "semibold", "bold"]);
        assert_eq!(LabelStyle::NAMES, ["plain", "pill"]);
        let mut s = Settings::default();
        s.dock.label_weight = LabelWeight::Bold;
        assert_eq!(
            changed_keys(&Settings::default(), &s),
            ["dock.label_weight"]
        );
    }

    #[test]
    fn integers_accept_a_fractional_value_by_rounding() {
        let p = parse(r#"{"dock": {"icon_px": 56.6}}"#).unwrap();
        assert_eq!(p.settings.dock.icon_px, 57);
    }

    #[test]
    fn a_section_that_is_not_an_object_takes_the_defaults() {
        let p = parse(r#"{"dock": [1], "glass": "x"}"#).unwrap();
        assert_eq!(p.settings, Settings::default());
        assert_eq!(p.warnings.len(), 2);
    }

    #[test]
    fn pins_without_a_target_are_dropped() {
        let p = parse(r#"{"dock": {"pinned": [{"name": "x"}, 4, {"path": "a.exe"}, {"aumid": "A!B", "path": ""}]}}"#).unwrap();
        assert_eq!(
            p.settings.dock.pinned,
            vec![pin(None, Some("a.exe")), pin(Some("A!B"), None)]
        );
        assert_eq!(p.warnings.len(), 2);
    }

    #[test]
    fn the_sync_record_keeps_only_non_empty_strings() {
        let p = parse(r#"{"dock": {"windows_pins": ["aumid:a", "", 3, "path:b"], "unpinned": 7}}"#)
            .unwrap();
        assert_eq!(p.settings.dock.windows_pins, ["aumid:a", "path:b"]);
        assert!(p.settings.dock.unpinned.is_empty());
        assert_eq!(p.warnings.len(), 1);
    }

    #[test]
    fn text_that_is_not_an_object_is_an_error() {
        assert!(matches!(parse("[]"), Err(Error::NotObject)));
        assert!(matches!(parse("{\"dock\": "), Err(Error::Json(_))));
        assert!(matches!(parse(""), Err(Error::Json(_))));
    }

    #[test]
    fn changed_keys_name_the_difference() {
        let a = Settings::default();
        let mut b = a.clone();
        assert!(changed_keys(&a, &b).is_empty());
        b.dock.icon_px = 60;
        b.glass.scheme = Scheme::Dark;
        b.dock.pinned.push(pin(None, Some("a.exe")));
        assert_eq!(
            changed_keys(&a, &b),
            ["dock.icon_px", "dock.pinned", "glass.scheme"]
        );
    }

    #[test]
    fn apply_changes_writes_the_difference_and_keeps_everything_else() {
        let mut existing = serde_json::from_str::<Value>(
            r#"{"extra": 1, "dock": {"icon_px": 1, "sparkle": true}}"#,
        )
        .unwrap();
        let old = Settings::default();
        let mut new = old.clone();
        new.dock.icon_px = 60;
        new.glass.scheme = Scheme::Dark;
        let Value::Object(e) = &mut existing else {
            panic!()
        };
        apply_changes(e, &old, &new);
        assert_eq!(*e, serde_json::from_str::<Obj>(r#"{"extra": 1, "dock": {"icon_px": 60, "sparkle": true}, "glass": {"scheme": "dark"}}"#).unwrap());
        // Nothing changed: nothing written.
        let mut empty = Obj::new();
        apply_changes(&mut empty, &old, &old);
        assert!(empty.is_empty());
    }
}

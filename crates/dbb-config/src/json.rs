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
mod tests;

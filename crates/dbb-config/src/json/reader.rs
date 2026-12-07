//! The reader of one JSON section: every bad value becomes the default plus one warning line.

use serde_json::Value;

use super::{Obj, ALL_MONITORS};
use crate::{check_date_format, AccentColor, Choice, ItemBackground, Num, Pin, TrayExpanded};

/// Reads one JSON object (the root or one section) and collects the warnings.
pub(super) struct Reader<'a> {
    map: Option<&'a Obj>,
    /// `"dock"`, or `""` for the root.
    section: &'static str,
    warnings: &'a mut Vec<String>,
}

impl<'a> Reader<'a> {
    pub(super) fn root(map: &'a Obj, warnings: &'a mut Vec<String>) -> Self {
        Self {
            map: Some(map),
            section: "",
            warnings,
        }
    }

    pub(super) fn section(
        root: &'a Obj,
        section: &'static str,
        warnings: &'a mut Vec<String>,
    ) -> Self {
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

    pub(super) fn get(&self, key: &str) -> Option<&'a Value> {
        self.map.and_then(|m| m.get(key))
    }

    fn bad(&mut self, key: &str, expected: &str) {
        let name = self.full(key);
        self.warnings
            .push(format!("{name}: expected {expected}, using the default"));
    }

    pub(super) fn flag(&mut self, key: &str, default: bool) -> bool {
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
    pub(super) fn per_monitor(&mut self, key: &str) -> TrayExpanded {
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

    pub(super) fn px(&mut self, key: &str, r: &Num) -> u32 {
        self.num(key, r).round() as u32
    }

    pub(super) fn float(&mut self, key: &str, r: &Num) -> f32 {
        self.num(key, r) as f32
    }

    pub(super) fn choice<C: Choice>(&mut self, key: &str) -> C {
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
    pub(super) fn text(&mut self, key: &str, default: &str) -> String {
        match self.get(key) {
            None => default.to_string(),
            Some(Value::String(s)) if !s.is_empty() => s.clone(),
            Some(_) => {
                self.bad(key, "a non-empty string");
                default.to_string()
            }
        }
    }

    /// `accent.color`: `default`, `system` or `#rrggbb`.
    pub(super) fn accent(&mut self, key: &str) -> AccentColor {
        match self.get(key) {
            None => AccentColor::default(),
            Some(v) => v
                .as_str()
                .and_then(AccentColor::from_text)
                .unwrap_or_else(|| {
                    self.bad(key, "default, system or #rrggbb");
                    AccentColor::default()
                }),
        }
    }

    /// `clock.date_format`: trimmed text, `none` or a picture of 1 to 32 characters without control characters. An
    /// empty text means the default.
    pub(super) fn date_format(&mut self, key: &str, default: &str) -> String {
        match self.get(key) {
            None => default.to_string(),
            Some(Value::String(s)) if s.trim().is_empty() => default.to_string(),
            Some(v) => match v.as_str().and_then(check_date_format) {
                Some(s) => s.to_string(),
                None => {
                    self.bad(key, "none or a date picture of up to 32 characters");
                    default.to_string()
                }
            },
        }
    }

    pub(super) fn pins(&mut self, key: &str) -> Vec<Pin> {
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
    pub(super) fn strings(&mut self, key: &str) -> Vec<String> {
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
pub(super) fn item_background(root: &Obj, warnings: &mut Vec<String>) -> ItemBackground {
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
        media: r.flag("media", d.media),
    }
}

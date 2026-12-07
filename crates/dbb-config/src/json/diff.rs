//! The difference between two settings: the keys to write into a file and the keys that changed.

use std::collections::BTreeMap;

use serde_json::Value;

use super::{to_value, Obj};
use crate::Settings;

/// Writes the keys that differ between `old` and `new` into `root` (a dotted key such as `dock.icon_px` makes its
/// section when it is missing). Every other key of `root` stays as it is: keys the settings have at their default
/// are not added, and keys this version does not know (or a newer one wrote) are kept. The dotted keys in `forced` are
/// written even when `old` and `new` agree: the file may hold a bad or clamped value that reads as the same setting.
pub(crate) fn apply_changes(root: &mut Obj, old: &Settings, new: &Settings, forced: &[&str]) {
    let (mut a, mut b) = (BTreeMap::new(), BTreeMap::new());
    flatten("", &to_value(old), &mut a);
    flatten("", &to_value(new), &mut b);
    let wanted = |k: &String, v: &Value| a.get(k) != Some(v) || forced.contains(&k.as_str());
    for (key, value) in b.into_iter().filter(|(k, v)| wanted(k, v)) {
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
const LEAF_OBJECTS: [&str; 2] = ["top_bar.tray_expanded", "motion.fps_ratio"];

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

//! The difference between two settings: the keys to write into a file and the keys that changed.

use std::collections::BTreeMap;

use serde_json::Value;

use super::{to_value, Obj};
use crate::{Settings, LEAF_OBJECTS};

/// Keys `(section, key)` an earlier version wrote and no version reads any more: the next write takes them out of the
/// file. Retired: the launcher's `in_fullscreen` (the launcher works over full-screen apps always) and the top bar's
/// `item_background` object (the per-item plates are gone).
const RETIRED_KEYS: [(&str, &str); 2] = [
    ("launcher", "in_fullscreen"),
    ("top_bar", "item_background"),
];

/// Whether the dotted `key` is a retired key or lies under one (`top_bar.item_background.plate`).
pub(crate) fn is_retired_key(key: &str) -> bool {
    RETIRED_KEYS.iter().any(|(section, retired)| {
        key.strip_prefix(section)
            .and_then(|rest| rest.strip_prefix('.'))
            .and_then(|rest| rest.strip_prefix(retired))
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
    })
}

/// Writes the keys that differ between `old` and `new` into `root` (a dotted key such as `dock.icon_px` makes its
/// section when it is missing). Every other key of `root` stays as it is: keys the settings have at their default
/// are not added, and keys this version does not know (or a newer one wrote) are kept, except [`RETIRED_KEYS`]. The
/// dotted keys in `forced` are written even when `old` and `new` agree: the file may hold a bad or clamped value that
/// reads as the same setting.
pub(crate) fn apply_changes(root: &mut Obj, old: &Settings, new: &Settings, forced: &[&str]) {
    for (section, key) in RETIRED_KEYS {
        remove_key(root, &format!("{section}.{key}"));
    }
    let (mut a, mut b) = (BTreeMap::new(), BTreeMap::new());
    flatten("", &to_value(old), &mut a);
    flatten("", &to_value(new), &mut b);
    let wanted = |k: &String, v: &Value| a.get(k) != Some(v) || forced.contains(&k.as_str());
    // A key `old` had and `new` lacks (`launcher.pinned` back to absent) leaves the file.
    for key in a.keys().filter(|k| !b.contains_key(*k)) {
        remove_key(root, key);
    }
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

/// Removes the dotted `key` from `root`; a missing section or key is nothing to do.
fn remove_key(root: &mut Obj, key: &str) {
    let mut parts: Vec<&str> = key.split('.').collect();
    let leaf = parts.pop().unwrap_or_default();
    let mut at = root;
    for part in parts {
        match at.get_mut(part) {
            Some(Value::Object(next)) => at = next,
            _ => return,
        }
    }
    at.remove(leaf);
}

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
/// "apply the difference" of 7.1: the shell re-reads the file on a notification and acts on these keys only. A key that
/// only one of them has (`launcher.pinned` while it is absent) counts as changed.
pub fn changed_keys(old: &Settings, new: &Settings) -> Vec<String> {
    let (mut a, mut b) = (BTreeMap::new(), BTreeMap::new());
    flatten("", &to_value(old), &mut a);
    flatten("", &to_value(new), &mut b);
    let gone = a.keys().filter(|k| !b.contains_key(*k));
    let mut keys: Vec<String> = b
        .iter()
        .filter(|(k, v)| a.get(*k) != Some(*v))
        .map(|(k, _)| k.clone())
        .chain(gone.cloned())
        .collect();
    keys.sort();
    keys
}

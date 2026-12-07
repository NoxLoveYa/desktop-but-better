//! Settings as a list of dotted leaves, and back: the generic walk that `apply`, `diff` and `import` share.

use serde_json::{Map, Value};

/// Keys whose object is one value: its own keys are device names (`\\.\DISPLAY1`, with dots), not settings keys.
const LEAF_OBJECTS: [&str; 2] = ["top_bar.tray_expanded", "motion.fps_ratio"];

/// A walk stopped by a limit of the import.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Limit {
    /// A key has more than `max_depth` parts.
    Depth,
    /// More than `max_leaves` values.
    Leaves,
}

/// The leaves of `v` as `(dotted key, value)`, in document order. An empty object is a leaf too.
pub(super) fn flatten(v: &Value) -> Vec<(String, Value)> {
    let mut out = Vec::new();
    let _ = flatten_limited(v, usize::MAX, usize::MAX, &mut out);
    out
}

/// `flatten` that gives up at a key of more than `max_depth` parts (`a.b.c.d` is 4) or at `max_leaves` values.
pub(super) fn flatten_limited(
    v: &Value,
    max_depth: usize,
    max_leaves: usize,
    out: &mut Vec<(String, Value)>,
) -> Result<(), Limit> {
    walk("", v, 0, max_depth, max_leaves, out)
}

fn walk(
    prefix: &str,
    v: &Value,
    depth: usize,
    max_depth: usize,
    max_leaves: usize,
    out: &mut Vec<(String, Value)>,
) -> Result<(), Limit> {
    match v {
        Value::Object(m)
            if prefix.is_empty() || (!m.is_empty() && !LEAF_OBJECTS.contains(&prefix)) =>
        {
            for (k, child) in m {
                if depth + 1 > max_depth {
                    return Err(Limit::Depth);
                }
                let key = if prefix.is_empty() {
                    k.clone()
                } else {
                    format!("{prefix}.{k}")
                };
                walk(&key, child, depth + 1, max_depth, max_leaves, out)?;
            }
            Ok(())
        }
        other => {
            if out.len() >= max_leaves {
                return Err(Limit::Leaves);
            }
            out.push((prefix.to_string(), other.clone()));
            Ok(())
        }
    }
}

/// Sets the leaf `key` (`dock.icon_px`) in the nested object `root`, making the sections it needs.
pub(super) fn set_path(root: &mut Value, key: &str, value: Value) {
    let mut at = root;
    for part in key.split('.') {
        if !at.is_object() {
            *at = Value::Object(Map::new());
        }
        let Value::Object(map) = at else {
            unreachable!("made an object just above")
        };
        at = map.entry(part.to_string()).or_insert(Value::Null);
    }
    *at = value;
}

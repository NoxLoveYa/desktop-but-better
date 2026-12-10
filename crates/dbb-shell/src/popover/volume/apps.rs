//! The Apps section of the Sound popover (docs/audio-items.md 3.2, 6): the rows from the mixer's state, their names and
//! icon targets, the "on <device>" tag, the order they keep while the popover is open, and which of them fit.

use std::collections::HashMap;

use dbb_win::audio::{
    label_of,
    mixer::{Row, RowKey},
    Device,
};

use crate::apps::{identity, launch::Target};
use crate::dock::items::name_of;

/// The most app rows shown; the rest are behind "Volume mixer… (+n)".
pub const MAX_APPS: usize = 8;
pub const SYSTEM_SOUNDS: &str = "System sounds";
pub const NO_APPS: &str = "No app is playing sound";
/// The group of the system sounds row (`dbb_win::audio::mixer::RowKey::group`).
const SYSTEM_GROUP: &str = "system";

/// One row of the section.
#[derive(Clone, Debug, PartialEq)]
pub struct AppRow {
    pub key: RowKey,
    pub name: String,
    /// What the icon is drawn from (`None`: the system sounds, or an app the mixer knows nothing of).
    pub icon: Option<Target>,
    pub system: bool,
    pub active: bool,
    pub volume: f32,
    pub muted: bool,
    /// "on Headset": the row's sessions are on an output other than the current one.
    pub on: Option<String>,
    /// The app's sessions ended while the pointer was on the section: the row stays until the pointer leaves, and does
    /// nothing meanwhile.
    pub gone: bool,
}

impl AppRow {
    pub fn percent(&self) -> u32 {
        (self.volume.clamp(0.0, 1.0) * 100.0).round() as u32
    }
}

/// App names, with the text of the resource strings sessions sometimes carry kept (resolving one loads a module).
pub struct Names {
    indirect: fn(&str) -> Option<String>,
    cache: HashMap<String, Option<String>>,
}

impl Names {
    pub fn new(indirect: fn(&str) -> Option<String>) -> Self {
        Self {
            indirect,
            cache: HashMap::new(),
        }
    }

    fn resolve(&mut self, s: &str) -> Option<String> {
        let indirect = self.indirect;
        self.cache
            .entry(s.to_string())
            .or_insert_with(|| indirect(s))
            .clone()
    }

    /// The name of a row: the display name a session set (a `@` resource string is loaded; one that gives nothing
    /// counts as none), else the name the dock would give the app, else "App".
    pub fn of(&mut self, row: &Row) -> String {
        if row.system {
            return SYSTEM_SOUNDS.to_string();
        }
        let display = row.display_name.as_deref().map(str::trim).unwrap_or("");
        let shown = if display.starts_with('@') {
            self.resolve(display)
        } else {
            Some(display.to_string())
        };
        if let Some(n) = shown
            .map(|n| n.trim().to_string())
            .filter(|n| !n.is_empty())
        {
            return n;
        }
        let image = row.image.as_deref().filter(|s| !s.trim().is_empty());
        let id = identity::resolve(row.aumid.as_deref(), image, row.pid, "");
        let name = name_of(None, Some(&id), image);
        if name.is_empty() {
            "App".to_string()
        } else {
            name
        }
    }
}

fn target_of(row: &Row) -> Option<Target> {
    if row.system {
        return None;
    }
    let keep = |s: &Option<String>| s.clone().filter(|s| !s.trim().is_empty());
    let t = Target {
        aumid: keep(&row.aumid),
        path: keep(&row.image),
        args: None,
    };
    (t.aumid.is_some() || t.path.is_some()).then_some(t)
}

/// The short name of an output for a tag: the main text of its row.
pub fn short_name(d: &Device) -> String {
    label_of(Some(&d.desc), d.adapter.as_deref(), &d.name).0
}

/// "on Headset" for rows on an output other than the current one; none for the current one and for an output the
/// list does not know.
pub fn tag_of(device_id: &str, current: Option<&str>, devices: &[Device]) -> Option<String> {
    if Some(device_id) == current {
        return None;
    }
    devices
        .iter()
        .find(|d| d.id == device_id)
        .map(|d| format!("on {}", short_name(d)))
}

/// The rows for the mixer's state, in the order of a first read (6.3): rows on the current output first, active before
/// inactive, each by name, the system sounds last. Only the system sounds of the current output are listed.
pub fn rows_of(
    mixer: &[Row],
    current: Option<&str>,
    devices: &[Device],
    names: &mut Names,
) -> Vec<AppRow> {
    let mut out: Vec<(bool, bool, bool, String, AppRow)> = Vec::new();
    for r in mixer {
        let on_current = Some(r.key.device_id.as_str()) == current;
        if r.system && (!on_current || out.iter().any(|o| o.4.system)) {
            continue;
        }
        let name = names.of(r);
        let row = AppRow {
            key: r.key.clone(),
            name: name.clone(),
            icon: target_of(r),
            system: r.system,
            active: r.active,
            volume: r.volume,
            muted: r.muted,
            on: tag_of(&r.key.device_id, current, devices),
            gone: false,
        };
        out.push((r.system, !on_current, !r.active, name.to_lowercase(), row));
    }
    out.sort_by(|a, b| (a.0, a.1, a.2, &a.3).cmp(&(b.0, b.1, b.2, &b.3)));
    out.into_iter().map(|o| o.4).collect()
}

fn is_system(k: &RowKey) -> bool {
    k.group == SYSTEM_GROUP
}

/// The order the rows keep (6.3): `old` is what the popover shows, `new` the order of a fresh read. A row that is still
/// there keeps its place; a new one goes at the end (before the system sounds); a row that is gone stays while the
/// pointer is in the section and closes up once it is not. The system sounds row follows the current output (its key
/// holds the device): a new one takes the place of the old one, there are never two. With no `old` the order is the
/// fresh one.
pub fn merge(old: &[RowKey], new: &[RowKey], pointer_in_section: bool) -> Vec<RowKey> {
    if old.is_empty() {
        return new.to_vec();
    }
    let mut out: Vec<RowKey> = old
        .iter()
        .filter(|k| pointer_in_section || new.contains(k))
        .cloned()
        .collect();
    for k in new.iter().filter(|k| !old.contains(k)) {
        if is_system(k) {
            if let Some(shown) = out.iter_mut().find(|o| is_system(o)) {
                *shown = k.clone();
                continue;
            }
        }
        let at = if !is_system(k) && out.last().is_some_and(is_system) {
            out.len() - 1
        } else {
            out.len()
        };
        out.insert(at, k.clone());
    }
    out
}

/// The rows in the order `order` gives: the fresh row where there is one, else the last one shown, marked gone.
pub fn freeze(order: &[RowKey], fresh: &[AppRow], shown: &[AppRow]) -> Vec<AppRow> {
    order
        .iter()
        .filter_map(|k| {
            fresh.iter().find(|r| r.key == *k).cloned().or_else(|| {
                shown.iter().find(|r| r.key == *k).map(|r| AppRow {
                    gone: true,
                    ..r.clone()
                })
            })
        })
        .collect()
}

/// The rows to show when there is room for `n`: the first ones, and the system sounds when it is last, so the row the
/// user can always count on is not the first to go.
pub fn shown(rows: &[AppRow], n: usize) -> Vec<AppRow> {
    if rows.len() <= n {
        return rows.to_vec();
    }
    match rows.last() {
        Some(last) if last.system && n > 0 => rows[..n - 1]
            .iter()
            .chain(std::iter::once(last))
            .cloned()
            .collect(),
        _ => rows[..n].to_vec(),
    }
}

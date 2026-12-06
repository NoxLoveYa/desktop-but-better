//! The items of the dock (pure, docs/shell-design.md 6.1): pinned apps in pin order, then a divider, then the running
//! apps that are not pinned, each with what the dock draws and does for it.

use std::hash::{Hash, Hasher};

use dbb_config::Pin;

use super::layout::Kind;
use crate::apps::launch::Target;
use crate::apps::{AppId, AppInfo};

/// One icon of the dock.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    /// Stable across rebuilds (animations are keyed by it): the first identity of the item.
    pub key: String,
    /// How to start it and what its icon is; `None` for an app we know nothing about (a process id).
    pub target: Option<Target>,
    /// The running app this item stands for, as the model has it (windows, foreground, attention, starting).
    pub app: Option<AppInfo>,
    pub pinned: bool,
    /// The Start button (`dock.start_button`): drawn with the Windows glyph, never pinned, never running.
    pub start: bool,
    /// Label text.
    pub name: String,
}

/// Key of the Start item: no app identity has this form (`AppId::key` gives `path:`, `aumid:` or `pid:`).
pub const START_KEY: &str = "dbb:start";

/// What a click on the Start item asks of Windows (the dock only routes it; `top_bar::system` does it).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StartAction {
    /// Left click: open Start, as the top bar's Windows glyph does.
    OpenStart,
    /// Right click: the "power user" menu, which Windows opens with Win+X.
    PowerMenu,
}

impl Item {
    /// The Start button item.
    pub fn start() -> Self {
        Self {
            key: START_KEY.to_string(),
            target: None,
            app: None,
            pinned: false,
            start: true,
            name: "Start".to_string(),
        }
    }

    /// What a click with the left (`right` false) or right button does when this is the Start item; `None` for every
    /// other item (its click launches or activates, its right click opens the icon menu).
    pub fn start_action(&self, right: bool) -> Option<StartAction> {
        self.start.then_some(if right {
            StartAction::PowerMenu
        } else {
            StartAction::OpenStart
        })
    }

    pub fn running(&self) -> bool {
        self.app.as_ref().is_some_and(AppInfo::is_running)
    }

    pub fn foreground(&self) -> bool {
        self.app.as_ref().is_some_and(|a| a.foreground)
    }

    pub fn attention(&self) -> bool {
        self.app.as_ref().is_some_and(|a| a.attention)
    }

    pub fn starting(&self) -> bool {
        self.app.as_ref().is_some_and(|a| a.starting)
    }

    /// A number for animation ids: the same for the same key in one process.
    pub fn hash(&self) -> u64 {
        key_hash(&self.key)
    }
}

/// [`Item::hash`] of the item with this key.
pub fn key_hash(key: &str) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    key.hash(&mut h);
    h.finish()
}

/// One slot of the dock: an item or the divider.
#[derive(Clone, Debug, PartialEq)]
pub enum Slot {
    Item(Item),
    Divider,
}

impl Slot {
    pub fn kind(&self) -> Kind {
        match self {
            Slot::Item(_) => Kind::Icon,
            Slot::Divider => Kind::Divider,
        }
    }

    pub fn item(&self) -> Option<&Item> {
        match self {
            Slot::Item(i) => Some(i),
            Slot::Divider => None,
        }
    }
}

/// The identities a running app can have that match this pin: its AUMID, its path. A pin by the path of
/// `explorer.exe` also matches File Explorer's folder windows, which are known by [`AppId::explorer`].
pub fn pin_ids(pin: &Pin) -> Vec<AppId> {
    let aumid = pin.aumid.as_deref().and_then(AppId::from_aumid);
    let path = pin.path.as_deref().and_then(AppId::from_path);
    let explorer = pin
        .path
        .as_deref()
        .is_some_and(AppId::is_explorer_image)
        .then(AppId::explorer);
    aumid.into_iter().chain(path).chain(explorer).collect()
}

/// The key of the pinned item `ids` belongs to when `before` items precede it: its first identity, else its position.
fn pin_key(ids: &[AppId], before: usize) -> String {
    ids.first()
        .map_or_else(|| format!("pin:{before}"), AppId::key)
}

/// The pins that make a pinned item, in order, as `(index into pins, the item's key)`. A pin with nothing to start
/// and a repeat of an app make none (as in [`build`]); they keep their place in the list.
pub fn pin_slots(pins: &[Pin]) -> Vec<(usize, String)> {
    let mut out: Vec<(usize, String)> = Vec::new();
    for (i, pin) in pins.iter().enumerate() {
        if Target::from_pin(pin).is_none() {
            continue;
        }
        let key = pin_key(&pin_ids(pin), out.len());
        if out.iter().any(|(_, k)| *k == key) {
            continue;
        }
        out.push((i, key));
    }
    out
}

/// Moves the pinned item at position `from` to position `to` (positions among the pinned items, as [`pin_slots`]
/// lists them). `expected` are the keys of the pinned items the caller saw: when `pins` no longer gives exactly those
/// (the settings window or a hand edit changed them meanwhile) nothing moves. Pins that make no item stay where they
/// are. `true` when the order changed.
pub fn reorder_pins(pins: &mut [Pin], expected: &[String], from: usize, to: usize) -> bool {
    let slots = pin_slots(pins);
    if slots.len() != expected.len() || slots.iter().zip(expected).any(|((_, k), e)| k != e) {
        return false;
    }
    if from >= slots.len() || to >= slots.len() || from == to {
        return false;
    }
    let mut moved: Vec<Pin> = slots.iter().map(|(i, _)| pins[*i].clone()).collect();
    let pin = moved.remove(from);
    moved.insert(to, pin);
    for ((i, _), pin) in slots.iter().zip(moved) {
        pins[*i] = pin;
    }
    true
}

/// A label for an app with no name of its own: the pin's name, else the file name of its path without extension, else
/// the last part of its AUMID.
pub fn name_of(pin_name: Option<&str>, id: Option<&AppId>, path: Option<&str>) -> String {
    if let Some(n) = pin_name.map(str::trim).filter(|n| !n.is_empty()) {
        return n.to_string();
    }
    let stem = |p: &str| {
        let file = p.rsplit(['\\', '/']).next().unwrap_or(p);
        let stem = file.rsplit_once('.').map_or(file, |(s, _)| s);
        capitalise(stem)
    };
    if let Some(p) = path.map(str::trim).filter(|p| !p.is_empty()) {
        return stem(p);
    }
    match id {
        Some(AppId::Path(p)) => stem(p),
        Some(AppId::Aumid(a)) => {
            // `Package_hash!App` -> `Package`; `Vendor.Product` -> `Product`.
            let head = a.split('!').next().unwrap_or(a);
            let head = head.split('_').next().unwrap_or(head);
            capitalise(head.rsplit('.').next().unwrap_or(head))
        }
        _ => String::new(),
    }
}

fn capitalise(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().chain(c).collect(),
        None => String::new(),
    }
}

/// The slots for `pins` and the running `apps` (model order): pinned apps first, each with the running app that
/// matches it; then, when `show_running`, a divider and the other apps (those with a window, or starting).
pub fn build(pins: &[Pin], apps: &[AppInfo], show_running: bool) -> Vec<Slot> {
    let mut used = vec![false; apps.len()];
    let mut out: Vec<Slot> = Vec::new();
    for pin in pins {
        let Some(target) = Target::from_pin(pin) else {
            continue;
        };
        let ids = pin_ids(pin);
        let found = apps.iter().position(|a| ids.contains(&a.id));
        if let Some(i) = found {
            used[i] = true;
        }
        let app = found.map(|i| apps[i].clone());
        let key = pin_key(&ids, out.len());
        let name = name_of(pin.name.as_deref(), ids.first(), pin.path.as_deref());
        // The same app pinned twice shows once.
        if out.iter().any(|s| s.item().is_some_and(|i| i.key == key)) {
            continue;
        }
        out.push(Slot::Item(Item {
            key,
            target: Some(target),
            app,
            pinned: true,
            start: false,
            name,
        }));
    }
    if show_running {
        let rest: Vec<Item> = apps
            .iter()
            .zip(&used)
            .filter(|(a, used)| !**used && (a.is_running() || a.starting))
            .map(|(a, _)| Item {
                key: a.id.key(),
                target: running_target(a),
                app: Some(a.clone()),
                pinned: false,
                start: false,
                name: name_of(None, Some(&a.id), None),
            })
            .collect();
        if !rest.is_empty() {
            if !out.is_empty() {
                out.push(Slot::Divider);
            }
            out.extend(rest.into_iter().map(Slot::Item));
        }
    }
    out
}

/// `slots` with the Start item first (no divider after it) when `on` (`dock.start_button`).
pub fn with_start(mut slots: Vec<Slot>, on: bool) -> Vec<Slot> {
    if on {
        slots.insert(0, Slot::Item(Item::start()));
    }
    slots
}

/// How many slots at the front are the Start item (0 or 1): the pinned items begin after them.
pub fn lead(slots: &[Slot]) -> usize {
    slots
        .iter()
        .take_while(|s| s.item().is_some_and(|i| i.start))
        .count()
}

/// What a running app with no pin can be started and drawn from. An AUMID the apps folder does not list (Steam's
/// `valve.steam.client`) has no icon there, so the image of its first window's process is the fallback.
pub fn running_target(app: &AppInfo) -> Option<Target> {
    let mut target = target_of(&app.id)?;
    if target.path.is_none() {
        if let Some(w) = app.windows.first() {
            let pid = crate::apps::identity::process_id(windows::Win32::Foundation::HWND(
                w.hwnd as *mut _,
            ));
            target.path = crate::apps::identity::image_path(pid);
        }
    }
    Some(target)
}

/// The target an app identity alone gives.
pub fn target_of(id: &AppId) -> Option<Target> {
    match id {
        AppId::Aumid(a) => Some(Target::from_aumid(a.clone())),
        AppId::Path(p) => Some(Target::from_path(p.clone())),
        AppId::Process(_) => None,
    }
}

#[cfg(test)]
mod tests;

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
mod tests {
    use super::*;
    use crate::apps::WindowInfo;

    fn pin(aumid: Option<&str>, path: Option<&str>, name: Option<&str>) -> Pin {
        Pin {
            aumid: aumid.map(Into::into),
            path: path.map(Into::into),
            args: None,
            name: name.map(Into::into),
        }
    }

    fn app(id: AppId, windows: usize, fg: bool, starting: bool) -> AppInfo {
        let w = |h| WindowInfo {
            hwnd: h,
            title: String::new(),
            monitor: String::new(),
            minimized: false,
            attention: false,
            foreground: fg,
        };
        AppInfo {
            id,
            windows: (0..windows as isize).map(w).collect(),
            foreground: fg,
            attention: false,
            starting,
        }
    }

    fn path_id(p: &str) -> AppId {
        AppId::from_path(p).unwrap()
    }

    fn kinds(s: &[Slot]) -> Vec<Kind> {
        s.iter().map(Slot::kind).collect()
    }

    #[test]
    fn pinned_first_then_a_divider_then_the_other_running_apps() {
        let pins = [
            pin(None, Some(r"C:\a\one.exe"), None),
            pin(None, Some(r"C:\a\two.exe"), Some("Two!")),
        ];
        let apps = [
            app(path_id(r"c:\a\two.exe"), 1, false, false),
            app(path_id(r"c:\b\three.exe"), 2, true, false),
        ];
        let s = build(&pins, &apps, true);
        assert_eq!(
            kinds(&s),
            vec![Kind::Icon, Kind::Icon, Kind::Divider, Kind::Icon]
        );
        let item = |i: usize| s[i].item().unwrap();
        assert!(item(0).pinned && !item(0).running(), "pinned, not running");
        assert!(item(1).pinned && item(1).running());
        assert_eq!(item(1).name, "Two!");
        assert!(!item(3).pinned && item(3).foreground());
        assert_eq!(item(3).name, "Three");
    }

    #[test]
    fn a_pin_matches_the_running_app_by_aumid_or_by_path() {
        let pins = [pin(Some("Vendor.App!Main"), Some(r"C:\x\app.exe"), None)];
        for id in [
            AppId::from_aumid("vendor.app!main").unwrap(),
            path_id(r"C:\X\App.exe"),
        ] {
            let s = build(&pins, &[app(id, 1, false, false)], true);
            assert_eq!(s.len(), 1, "matched, so no second icon");
            assert!(s[0].item().unwrap().running());
        }
    }

    #[test]
    fn file_explorer_is_one_item_whichever_way_it_is_pinned() {
        let running = app(AppId::explorer(), 1, true, false);
        let other = app(path_id(r"c:\b\other.exe"), 1, false, false);
        // The pin the import writes (AUMID only), a pin by the image path, and one with both.
        let pins = [
            pin(
                Some("Microsoft.Windows.Explorer"),
                None,
                Some("File Explorer"),
            ),
            pin(None, Some(r"C:\Windows\explorer.exe"), None),
            pin(
                Some("Microsoft.Windows.Explorer"),
                Some(r"C:\Windows\explorer.exe"),
                None,
            ),
        ];
        for p in pins {
            let s = build(&[p], &[running.clone(), other.clone()], true);
            assert_eq!(
                kinds(&s),
                vec![Kind::Icon, Kind::Divider, Kind::Icon],
                "pinned Explorer, divider, the other app"
            );
            let explorer = s[0].item().unwrap();
            assert!(explorer.pinned && explorer.running() && explorer.foreground());
            assert!(
                !s[2].item().unwrap().pinned,
                "only the other app is listed after the divider"
            );
        }
        // A window of explorer.exe that is not a folder window keeps its own item (it matches only a path pin).
        let desktop_like = app(path_id(r"c:\windows\explorer.exe"), 1, false, false);
        let s = build(
            &[pin(Some("Microsoft.Windows.Explorer"), None, None)],
            std::slice::from_ref(&desktop_like),
            true,
        );
        assert_eq!(kinds(&s), vec![Kind::Icon, Kind::Divider, Kind::Icon]);
        let s = build(
            &[pin(None, Some(r"C:\Windows\explorer.exe"), None)],
            &[desktop_like],
            true,
        );
        assert_eq!(kinds(&s), vec![Kind::Icon]);
        assert!(s[0].item().unwrap().running());
    }

    #[test]
    fn an_empty_aumid_in_a_pin_matches_nothing() {
        // The rule that an empty AUMID is no identity: the pin falls back to its path, and a running app with an empty
        // AUMID is never matched by it.
        let pins = [pin(Some(""), Some(r"C:\a.exe"), None)];
        assert_eq!(pin_ids(&pins[0]), vec![path_id(r"c:\a.exe")]);
        assert!(pin_ids(&pin(Some(" "), None, None)).is_empty());
        let s = build(&pins, &[app(path_id(r"c:\a.exe"), 1, false, false)], true);
        assert!(s.len() == 1 && s[0].item().unwrap().running());
    }

    #[test]
    fn no_divider_when_one_side_is_empty() {
        let pins = [pin(None, Some(r"C:\a.exe"), None)];
        assert_eq!(kinds(&build(&pins, &[], true)), vec![Kind::Icon]);
        let apps = [app(path_id(r"c:\b.exe"), 1, false, false)];
        assert_eq!(kinds(&build(&[], &apps, true)), vec![Kind::Icon]);
        assert!(build(&[], &[], true).is_empty());
    }

    #[test]
    fn running_apps_can_be_left_out() {
        let pins = [pin(None, Some(r"C:\a.exe"), None)];
        let apps = [
            app(path_id(r"c:\a.exe"), 1, true, false),
            app(path_id(r"c:\b.exe"), 1, false, false),
        ];
        let s = build(&pins, &apps, false);
        assert_eq!(kinds(&s), vec![Kind::Icon]);
        assert!(
            s[0].item().unwrap().foreground(),
            "a pinned app still shows its state"
        );
    }

    #[test]
    fn a_starting_app_without_a_window_gets_an_icon_and_a_dead_pin_is_dropped() {
        let apps = [app(path_id(r"c:\b.exe"), 0, false, true)];
        let s = build(&[], &apps, true);
        assert_eq!(s.len(), 1);
        assert!(s[0].item().unwrap().starting() && !s[0].item().unwrap().running());
        assert!(
            build(&[Pin::default()], &[], true).is_empty(),
            "a pin with nothing to start is not shown"
        );
    }

    #[test]
    fn the_same_app_pinned_twice_shows_once() {
        let p = pin(None, Some(r"C:\a.exe"), None);
        assert_eq!(build(&[p.clone(), p], &[], true).len(), 1);
    }

    #[test]
    fn the_start_item_is_first_never_pinned_never_running_and_not_in_the_pins() {
        let pins = [pin(None, Some(r"C:\a\one.exe"), None)];
        let apps = [
            app(path_id(r"c:\a\one.exe"), 1, true, false),
            app(path_id(r"c:\b\two.exe"), 1, false, false),
        ];
        let without = with_start(build(&pins, &apps, true), false);
        assert_eq!(
            without,
            build(&pins, &apps, true),
            "off: the items are what `build` gives"
        );
        assert!(without.iter().filter_map(Slot::item).all(|i| !i.start));
        let with = with_start(build(&pins, &apps, true), true);
        assert_eq!(
            kinds(&with),
            vec![Kind::Icon, Kind::Icon, Kind::Divider, Kind::Icon],
            "one icon wider, no divider after Start"
        );
        let start = with[0].item().unwrap();
        assert!(
            start.start
                && !start.pinned
                && !start.running()
                && !start.foreground()
                && !start.attention()
                && !start.starting()
        );
        assert_eq!(
            (start.key.as_str(), start.name.as_str()),
            (START_KEY, "Start")
        );
        assert!(
            start.target.is_none() && start.app.is_none(),
            "no app to launch or match"
        );
        assert_eq!(lead(&with), 1);
        assert_eq!(lead(&without), 0);
        // The pinned items follow it unchanged, and the pins the dock saves are the ones without it.
        let pinned: Vec<&Item> = with
            .iter()
            .filter_map(Slot::item)
            .filter(|i| i.pinned)
            .collect();
        assert_eq!(pinned.len(), 1);
        assert_eq!(pin_slots(&pins).len(), 1, "Start is no pin");
        assert!(with.iter().filter_map(Slot::item).skip(1).all(|i| !i.start));
        // With nothing else to show, the Start item is the whole dock.
        assert_eq!(with_start(build(&[], &[], true), true).len(), 1);
    }

    #[test]
    fn a_click_on_the_start_item_opens_start_and_a_right_click_the_power_menu() {
        let start = Item::start();
        assert_eq!(start.start_action(false), Some(StartAction::OpenStart));
        assert_eq!(start.start_action(true), Some(StartAction::PowerMenu));
        // Any other item keeps its own click (launch / activate) and its icon menu.
        let s = build(&[pin(None, Some(r"C:\a.exe"), None)], &[], true);
        let other = s[0].item().unwrap();
        assert_eq!(
            (other.start_action(false), other.start_action(true)),
            (None, None)
        );
    }

    fn keys(pins: &[Pin]) -> Vec<String> {
        pin_slots(pins).into_iter().map(|(_, k)| k).collect()
    }

    fn paths(pins: &[Pin]) -> Vec<&str> {
        pins.iter()
            .map(|p| p.path.as_deref().unwrap_or("-"))
            .collect()
    }

    #[test]
    fn pin_slots_match_what_build_shows_and_skip_dead_pins_and_repeats() {
        let pins = [
            pin(None, Some(r"C:\a.exe"), None),
            Pin::default(),
            pin(None, Some(r"C:\b.exe"), None),
            pin(None, Some(r"c:\A.EXE"), None),
            pin(None, Some(r"C:\c.exe"), None),
        ];
        let slots = pin_slots(&pins);
        assert_eq!(
            slots.iter().map(|(i, _)| *i).collect::<Vec<_>>(),
            vec![0, 2, 4]
        );
        let built: Vec<String> = build(&pins, &[], true)
            .iter()
            .filter_map(Slot::item)
            .map(|i| i.key.clone())
            .collect();
        assert_eq!(
            built,
            keys(&pins),
            "the same keys in the same order as the dock's items"
        );
    }

    #[test]
    fn a_pinned_item_moves_to_another_position() {
        let mut pins = vec![
            pin(None, Some(r"C:\a.exe"), None),
            pin(None, Some(r"C:\b.exe"), None),
            pin(None, Some(r"C:\c.exe"), None),
            pin(None, Some(r"C:\d.exe"), None),
        ];
        let k = keys(&pins);
        assert!(reorder_pins(&mut pins, &k, 0, 2));
        assert_eq!(
            paths(&pins),
            [r"C:\b.exe", r"C:\c.exe", r"C:\a.exe", r"C:\d.exe"]
        );
        let k = keys(&pins);
        assert!(reorder_pins(&mut pins, &k, 3, 0));
        assert_eq!(
            paths(&pins),
            [r"C:\d.exe", r"C:\b.exe", r"C:\c.exe", r"C:\a.exe"]
        );
    }

    #[test]
    fn reordering_keeps_pins_that_make_no_item_where_they_are() {
        let mut pins = vec![
            pin(None, Some(r"C:\a.exe"), None),
            Pin::default(),
            pin(None, Some(r"C:\b.exe"), None),
        ];
        let k = keys(&pins);
        assert!(reorder_pins(&mut pins, &k, 0, 1));
        assert_eq!(paths(&pins), [r"C:\b.exe", "-", r"C:\a.exe"]);
    }

    #[test]
    fn a_stale_or_pointless_reorder_changes_nothing() {
        let mut pins = vec![
            pin(None, Some(r"C:\a.exe"), None),
            pin(None, Some(r"C:\b.exe"), None),
        ];
        let before = pins.clone();
        let k = keys(&pins);
        assert!(!reorder_pins(&mut pins, &k, 1, 1), "same place");
        assert!(!reorder_pins(&mut pins, &k, 0, 2), "past the end");
        assert!(!reorder_pins(&mut pins, &k, 5, 0));
        // The caller saw three pins, the file has two: the settings changed under the drag.
        let mut stale = k.clone();
        stale.push("path:c:\\c.exe".into());
        assert!(!reorder_pins(&mut pins, &stale, 0, 1));
        let mut other = k.clone();
        other.swap(0, 1);
        assert!(
            !reorder_pins(&mut pins, &other, 0, 1),
            "same pins in another order than the caller saw"
        );
        assert_eq!(pins, before);
    }

    #[test]
    fn names_come_from_the_pin_then_the_path_then_the_aumid() {
        assert_eq!(name_of(Some("  Notes "), None, None), "Notes");
        assert_eq!(
            name_of(None, None, Some(r"C:\Tools\notepad++.exe")),
            "Notepad++"
        );
        assert_eq!(
            name_of(None, Some(&path_id(r"c:\tools\paint.exe")), None),
            "Paint"
        );
        let a = AppId::from_aumid("Microsoft.WindowsCalculator_8wekyb3d8bbwe!App").unwrap();
        assert_eq!(name_of(None, Some(&a), None), "Windowscalculator");
        assert_eq!(name_of(None, Some(&AppId::Process(3)), None), "");
    }

    #[test]
    fn keys_are_stable_and_distinct() {
        let apps = [
            app(path_id(r"c:\a.exe"), 1, false, false),
            app(path_id(r"c:\b.exe"), 1, false, false),
        ];
        let a = build(&[], &apps, true);
        let b = build(&[], &apps, true);
        assert_eq!(a[0].item().unwrap().hash(), b[0].item().unwrap().hash());
        assert_ne!(a[0].item().unwrap().hash(), a[1].item().unwrap().hash());
        // The same app keeps its key when it becomes pinned.
        let pinned = build(&[pin(None, Some(r"c:\a.exe"), None)], &apps, true);
        assert_eq!(pinned[0].item().unwrap().key, a[0].item().unwrap().key);
    }
}

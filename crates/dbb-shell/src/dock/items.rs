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
    /// Label text.
    pub name: String,
}

impl Item {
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
        let mut h = std::collections::hash_map::DefaultHasher::new();
        self.key.hash(&mut h);
        h.finish()
    }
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

/// The identities a running app can have that match this pin: its AUMID, its path.
pub fn pin_ids(pin: &Pin) -> Vec<AppId> {
    let aumid = pin.aumid.as_deref().and_then(AppId::from_aumid);
    let path = pin.path.as_deref().and_then(AppId::from_path);
    aumid.into_iter().chain(path).collect()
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
        let Some(target) = Target::from_pin(pin) else { continue };
        let ids = pin_ids(pin);
        let found = apps.iter().position(|a| ids.contains(&a.id));
        if let Some(i) = found {
            used[i] = true;
        }
        let app = found.map(|i| apps[i].clone());
        let key = ids.first().map_or_else(|| format!("pin:{}", out.len()), AppId::key);
        let name = name_of(pin.name.as_deref(), ids.first(), pin.path.as_deref());
        // The same app pinned twice shows once.
        if out.iter().any(|s| s.item().is_some_and(|i| i.key == key)) {
            continue;
        }
        out.push(Slot::Item(Item { key, target: Some(target), app, pinned: true, name }));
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

/// What a running app with no pin can be started and drawn from. An AUMID the apps folder does not list (Steam's
/// `valve.steam.client`) has no icon there, so the image of its first window's process is the fallback.
pub fn running_target(app: &AppInfo) -> Option<Target> {
    let mut target = target_of(&app.id)?;
    if target.path.is_none() {
        if let Some(w) = app.windows.first() {
            let pid = crate::apps::identity::process_id(windows::Win32::Foundation::HWND(w.hwnd as *mut _));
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
        Pin { aumid: aumid.map(Into::into), path: path.map(Into::into), args: None, name: name.map(Into::into) }
    }

    fn app(id: AppId, windows: usize, fg: bool, starting: bool) -> AppInfo {
        let w = |h| WindowInfo { hwnd: h, title: String::new(), monitor: String::new(), minimized: false, attention: false, foreground: fg };
        AppInfo { id, windows: (0..windows as isize).map(w).collect(), foreground: fg, attention: false, starting }
    }

    fn path_id(p: &str) -> AppId {
        AppId::from_path(p).unwrap()
    }

    fn kinds(s: &[Slot]) -> Vec<Kind> {
        s.iter().map(Slot::kind).collect()
    }

    #[test]
    fn pinned_first_then_a_divider_then_the_other_running_apps() {
        let pins = [pin(None, Some(r"C:\a\one.exe"), None), pin(None, Some(r"C:\a\two.exe"), Some("Two!"))];
        let apps = [app(path_id(r"c:\a\two.exe"), 1, false, false), app(path_id(r"c:\b\three.exe"), 2, true, false)];
        let s = build(&pins, &apps, true);
        assert_eq!(kinds(&s), vec![Kind::Icon, Kind::Icon, Kind::Divider, Kind::Icon]);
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
        for id in [AppId::from_aumid("vendor.app!main").unwrap(), path_id(r"C:\X\App.exe")] {
            let s = build(&pins, &[app(id, 1, false, false)], true);
            assert_eq!(s.len(), 1, "matched, so no second icon");
            assert!(s[0].item().unwrap().running());
        }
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
        let apps = [app(path_id(r"c:\a.exe"), 1, true, false), app(path_id(r"c:\b.exe"), 1, false, false)];
        let s = build(&pins, &apps, false);
        assert_eq!(kinds(&s), vec![Kind::Icon]);
        assert!(s[0].item().unwrap().foreground(), "a pinned app still shows its state");
    }

    #[test]
    fn a_starting_app_without_a_window_gets_an_icon_and_a_dead_pin_is_dropped() {
        let apps = [app(path_id(r"c:\b.exe"), 0, false, true)];
        let s = build(&[], &apps, true);
        assert_eq!(s.len(), 1);
        assert!(s[0].item().unwrap().starting() && !s[0].item().unwrap().running());
        assert!(build(&[Pin::default()], &[], true).is_empty(), "a pin with nothing to start is not shown");
    }

    #[test]
    fn the_same_app_pinned_twice_shows_once() {
        let p = pin(None, Some(r"C:\a.exe"), None);
        assert_eq!(build(&[p.clone(), p], &[], true).len(), 1);
    }

    #[test]
    fn names_come_from_the_pin_then_the_path_then_the_aumid() {
        assert_eq!(name_of(Some("  Notes "), None, None), "Notes");
        assert_eq!(name_of(None, None, Some(r"C:\Tools\notepad++.exe")), "Notepad++");
        assert_eq!(name_of(None, Some(&path_id(r"c:\tools\paint.exe")), None), "Paint");
        let a = AppId::from_aumid("Microsoft.WindowsCalculator_8wekyb3d8bbwe!App").unwrap();
        assert_eq!(name_of(None, Some(&a), None), "Windowscalculator");
        assert_eq!(name_of(None, Some(&AppId::Process(3)), None), "");
    }

    #[test]
    fn keys_are_stable_and_distinct() {
        let apps = [app(path_id(r"c:\a.exe"), 1, false, false), app(path_id(r"c:\b.exe"), 1, false, false)];
        let a = build(&[], &apps, true);
        let b = build(&[], &apps, true);
        assert_eq!(a[0].item().unwrap().hash(), b[0].item().unwrap().hash());
        assert_ne!(a[0].item().unwrap().hash(), a[1].item().unwrap().hash());
        // The same app keeps its key when it becomes pinned.
        let pinned = build(&[pin(None, Some(r"c:\a.exe"), None)], &apps, true);
        assert_eq!(pinned[0].item().unwrap().key, a[0].item().unwrap().key);
    }
}

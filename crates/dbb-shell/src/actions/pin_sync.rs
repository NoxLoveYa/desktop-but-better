//! The start-up sync of the Windows taskbar pins into `dock.pinned`.
//!
//! Every start reads the taskbar's pins (`taskband.rs`) and brings the dock's list in line with them, without undoing
//! what the user did in the dock. Two lists in the settings are the memory of that: `dock.windows_pins` (the pins the
//! last sync put in, by key) and `dock.unpinned` (Windows pins the user took out of the dock). Rules:
//!
//! - A Windows pin the dock does not have is added, unless it is in `unpinned`.
//! - A pin that an earlier sync added and Windows no longer pins is removed. Pins the user added in the dock stay.
//! - A synced pin that is gone from the dock was removed by the user: its key moves to `unpinned`, and it comes back
//!   only after Windows has dropped the pin and pinned it again (the key leaves `unpinned` as soon as Windows does not
//!   list it).
//! - A pin the dock already has and Windows lists counts as synced (the old one-time import wrote such pins).
//! - Order: the first sync (nothing synced yet) puts the Windows pins in Windows' order, the dock-only pins after
//!   them. Later syncs keep the dock's order: a new pin goes to its Windows position when the dock still has the synced
//!   pins in Windows' order, else at the end.
//!
//! A pin's key is `aumid:<lower case AUMID>`, else `path:<lower case path>`. Two pins are the same app when
//! `pins::same_app` says so or their dock identities (`dock::items::pin_ids`) share one (File Explorer by AUMID and by
//! `explorer.exe`).

use std::path::Path;

use dbb_config::{Pin, Settings};

use super::pins::{same_app, taskbar_dir};
use super::taskband;
use crate::dock::items::pin_ids;

/// What a sync changed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Sync {
    /// Windows pins put in the dock.
    pub added: usize,
    /// Dock pins taken out because Windows no longer pins them.
    pub removed: usize,
    /// The dock's list was put in Windows' order (the first sync).
    pub reordered: bool,
}

/// The key of a pin (see the module doc).
pub fn key_of(pin: &Pin) -> Option<String> {
    let aumid = pin
        .aumid
        .as_deref()
        .map(str::trim)
        .filter(|a| !a.is_empty());
    if let Some(a) = aumid {
        return Some(format!("aumid:{}", a.to_lowercase()));
    }
    let path = pin
        .path
        .as_deref()
        .map(str::trim)
        .filter(|p| !p.is_empty())?;
    Some(format!("path:{}", path.replace('/', "\\").to_lowercase()))
}

/// A pin that stands for `key`, to compare other pins with.
fn probe(key: &str) -> Pin {
    match key.split_once(':') {
        Some(("aumid", a)) => Pin {
            aumid: Some(a.to_string()),
            ..Pin::default()
        },
        Some(("path", p)) => Pin {
            path: Some(p.to_string()),
            ..Pin::default()
        },
        _ => Pin::default(),
    }
}

/// The same app, as the sync means it.
fn same(a: &Pin, b: &Pin) -> bool {
    if same_app(a, b) {
        return true;
    }
    let (x, y) = (pin_ids(a), pin_ids(b));
    x.iter().any(|id| y.contains(id))
}

/// Brings `pinned` in line with `windows` (the taskbar's pins in its order) as the module doc says, and updates the
/// record (`synced`, `unpinned`). `windows` must be what the taskbar really has: an empty list means "nothing pinned".
pub fn sync(
    pinned: &mut Vec<Pin>,
    synced: &mut Vec<String>,
    unpinned: &mut Vec<String>,
    windows: &[Pin],
) -> Sync {
    let mut out = Sync::default();

    // The Windows pins without repeats, with their keys.
    let mut win: Vec<(String, &Pin)> = Vec::new();
    for w in windows {
        let Some(key) = key_of(w) else { continue };
        if !win.iter().any(|(_, x)| same(x, w)) {
            win.push((key, w));
        }
    }
    let first = synced.is_empty();

    // What the user and Windows did since the last sync.
    let mut next_unpinned: Vec<String> = Vec::new();
    for key in synced.drain(..) {
        let p = probe(&key);
        let in_dock = pinned.iter().position(|d| same(d, &p));
        let in_win = |d: Option<&Pin>| {
            win.iter()
                .position(|(_, w)| same(w, &p) || d.is_some_and(|d| same(w, d)))
        };
        match in_dock {
            Some(i) => {
                if in_win(Some(&pinned[i])).is_none() {
                    // Unpinned in Windows: gone from the dock too (every copy of it).
                    let gone = pinned[i].clone();
                    let before = pinned.len();
                    pinned.retain(|d| !same(d, &gone));
                    out.removed += before - pinned.len();
                }
            }
            None => {
                // Removed in the dock; remembered while Windows still pins it.
                if let Some(i) = in_win(None) {
                    next_unpinned.push(win[i].0.clone());
                }
            }
        }
    }
    for key in unpinned.drain(..) {
        let p = probe(&key);
        if win.iter().any(|(_, w)| same(w, &p)) && !next_unpinned.contains(&key) {
            next_unpinned.push(key);
        }
    }
    let suppressed = |w: &Pin| next_unpinned.iter().any(|k| same(w, &probe(k)));
    let wanted: Vec<&(String, &Pin)> = win.iter().filter(|(_, w)| !suppressed(w)).collect();

    // Does the dock still list the pins it has from Windows in Windows' order?
    let places: Vec<usize> = wanted
        .iter()
        .filter_map(|(_, w)| pinned.iter().position(|d| same(d, w)))
        .collect();
    let in_order = places.windows(2).all(|p| p[0] < p[1]);

    for (_, w) in &wanted {
        if pinned.iter().any(|d| same(d, w)) {
            continue;
        }
        let at = if in_order && !first {
            insert_at(pinned, &wanted, w)
        } else {
            pinned.len()
        };
        pinned.insert(at, (*w).clone());
        out.added += 1;
    }

    if first {
        let before = pinned.clone();
        let mut rest = std::mem::take(pinned);
        let mut ordered = Vec::with_capacity(rest.len());
        for (_, w) in &wanted {
            if let Some(i) = rest.iter().position(|d| same(d, w)) {
                ordered.push(rest.remove(i));
            }
        }
        ordered.extend(rest);
        out.reordered = ordered.iter().zip(&before).any(|(a, b)| a != b);
        *pinned = ordered;
    }

    *synced = wanted.iter().map(|(k, _)| k.clone()).collect();
    *unpinned = next_unpinned;
    out
}

/// Where the Windows pin `w` goes in `pinned`: after the dock pin of the nearest earlier Windows pin, else before the
/// dock pin of the nearest later one, else at the end.
fn insert_at(pinned: &[Pin], wanted: &[&(String, &Pin)], w: &Pin) -> usize {
    let Some(me) = wanted.iter().position(|(_, x)| same(x, w)) else {
        return pinned.len();
    };
    let place = |x: &Pin| pinned.iter().position(|d| same(d, x));
    wanted[..me]
        .iter()
        .rev()
        .find_map(|(_, x)| place(x).map(|i| i + 1))
        .or_else(|| wanted[me + 1..].iter().find_map(|(_, x)| place(x)))
        .unwrap_or(pinned.len())
}

/// What `sync_now` did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Report {
    pub sync: Sync,
    /// `dock.pinned` before and after, as the dock labels them.
    pub before: Vec<String>,
    pub after: Vec<String>,
}

fn label(p: &Pin) -> String {
    let id = p.aumid.as_deref().or(p.path.as_deref()).unwrap_or("?");
    match &p.name {
        Some(n) => format!("{n} ({id})"),
        None => id.to_string(),
    }
}

/// Reads the taskbar's pins (`windows`, `None` when they could not be read: then nothing changes) and syncs the
/// settings file with them in one `dbb_config::update`.
pub fn sync_file(
    settings_file: &Path,
    windows: Option<&[Pin]>,
) -> Result<Option<Report>, dbb_config::Error> {
    let Some(windows) = windows else {
        return Ok(None);
    };
    let mut report = Report::default();
    dbb_config::update(settings_file, |s: &mut Settings| {
        report.before = s.dock.pinned.iter().map(label).collect();
        let d = &mut s.dock;
        report.sync = sync(&mut d.pinned, &mut d.windows_pins, &mut d.unpinned, windows);
        d.pins_imported = true;
        report.after = d.pinned.iter().map(label).collect();
    })?;
    Ok(Some(report))
}

/// The pins of the Windows taskbar now: the `FavoritesResolve` records completed from the `.lnk` folders; when the
/// registry has no such value, the `.lnk` files of the TaskBar folder in name order (the old import). `None` when
/// neither could be read.
pub fn read_windows_pins(
    env: &dyn Fn(&str) -> Option<String>,
    app_name: &dyn Fn(&str) -> Option<String>,
) -> Option<Vec<Pin>> {
    let dir = taskbar_dir();
    let mut files = dir
        .as_deref()
        .map(|d| taskband::read_links(d, false))
        .unwrap_or_default();
    if let Some(parent) = dir.as_deref().and_then(Path::parent) {
        files.extend(taskband::read_links(
            &parent.join("ImplicitAppShortcuts"),
            true,
        ));
    }
    match taskband::read_value() {
        Ok(Some(bytes)) => Some(taskband::pins_from(
            &taskband::parse_records(&bytes),
            &files,
            env,
            app_name,
        )),
        Ok(None) => {
            log::info!("pin sync: no Taskband value, reading the TaskBar folder");
            let dir = dir?;
            super::pins::read_taskbar_pins(&dir, env).ok()
        }
        Err(e) => {
            log::warn!("pin sync: {e}");
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pin(aumid: Option<&str>, path: Option<&str>) -> Pin {
        Pin {
            aumid: aumid.map(Into::into),
            path: path.map(Into::into),
            ..Pin::default()
        }
    }

    fn app(n: &str) -> Pin {
        pin(None, Some(&format!(r"C:\apps\{n}.exe")))
    }

    fn names(pins: &[Pin]) -> Vec<String> {
        pins.iter()
            .map(|p| {
                p.path
                    .clone()
                    .or(p.aumid.clone())
                    .unwrap()
                    .rsplit('\\')
                    .next()
                    .unwrap()
                    .trim_end_matches(".exe")
                    .to_string()
            })
            .collect()
    }

    #[derive(Default)]
    struct State {
        pinned: Vec<Pin>,
        synced: Vec<String>,
        unpinned: Vec<String>,
    }

    impl State {
        fn sync(&mut self, windows: &[Pin]) -> Sync {
            sync(
                &mut self.pinned,
                &mut self.synced,
                &mut self.unpinned,
                windows,
            )
        }

        fn names(&self) -> Vec<String> {
            names(&self.pinned)
        }
    }

    #[test]
    fn keys_prefer_the_aumid_and_ignore_case_and_slashes() {
        assert_eq!(
            key_of(&pin(Some("Vendor.App!Main"), Some(r"C:\x.exe"))).as_deref(),
            Some("aumid:vendor.app!main")
        );
        assert_eq!(
            key_of(&pin(Some(" "), Some("C:/X/A.EXE"))).as_deref(),
            Some(r"path:c:\x\a.exe")
        );
        assert_eq!(key_of(&Pin::default()), None);
    }

    #[test]
    fn the_first_sync_takes_windows_order_and_keeps_dock_only_pins_after_it() {
        let mut s = State {
            pinned: vec![app("c"), app("mine"), app("a")],
            ..State::default()
        };
        let r = s.sync(&[app("a"), app("b"), app("c")]);
        assert_eq!(s.names(), ["a", "b", "c", "mine"]);
        assert_eq!((r.added, r.removed, r.reordered), (1, 0, true));
        assert_eq!(s.synced.len(), 3);
        // The second start with nothing new changes nothing.
        let before = s.pinned.clone();
        assert_eq!(s.sync(&[app("a"), app("b"), app("c")]), Sync::default());
        assert_eq!(s.pinned, before);
    }

    #[test]
    fn an_existing_dock_pin_keeps_its_own_fields() {
        let mine = Pin {
            name: Some("Mine".into()),
            args: Some("-x".into()),
            ..app("a")
        };
        let mut s = State {
            pinned: vec![mine.clone()],
            ..State::default()
        };
        s.sync(&[app("a")]);
        assert_eq!(s.pinned, [mine]);
    }

    #[test]
    fn a_pin_made_in_windows_is_added_at_its_windows_position() {
        let mut s = State::default();
        s.sync(&[app("a"), app("c")]);
        let r = s.sync(&[app("a"), app("b"), app("c")]);
        assert_eq!(
            (s.names(), r.added),
            (["a", "b", "c"].map(String::from).to_vec(), 1)
        );
        // At the front and at the end too.
        s.sync(&[app("z"), app("a"), app("b"), app("c"), app("d")]);
        assert_eq!(s.names(), ["z", "a", "b", "c", "d"]);
    }

    #[test]
    fn after_the_user_reorders_new_pins_go_to_the_end() {
        let mut s = State::default();
        s.sync(&[app("a"), app("b"), app("c")]);
        s.pinned.swap(0, 2); // the user dragged c to the front
        s.sync(&[app("a"), app("n"), app("b"), app("c")]);
        assert_eq!(s.names(), ["c", "b", "a", "n"]);
    }

    #[test]
    fn a_pin_windows_dropped_goes_but_the_users_own_pins_stay() {
        let mut s = State::default();
        s.sync(&[app("a"), app("b")]);
        s.pinned.push(app("mine"));
        let r = s.sync(&[app("a")]);
        assert_eq!(
            (s.names(), r.removed),
            (["a", "mine"].map(String::from).to_vec(), 1)
        );
        assert_eq!(s.synced, [r"path:c:\apps\a.exe"]);
        // Windows has nothing pinned at all: only what was synced goes.
        let r = s.sync(&[]);
        assert_eq!((s.names(), r.removed), (vec!["mine".to_string()], 1));
        assert!(s.synced.is_empty());
    }

    #[test]
    fn a_pin_the_user_removed_stays_removed_until_windows_pins_it_again() {
        let mut s = State::default();
        s.sync(&[app("a"), app("b")]);
        s.pinned.retain(|p| names(std::slice::from_ref(p)) != ["b"]);
        let r = s.sync(&[app("a"), app("b")]);
        assert_eq!((s.names(), r.added), (vec!["a".to_string()], 0));
        assert_eq!(s.unpinned, [r"path:c:\apps\b.exe"]);
        // Still removed on the start after that.
        s.sync(&[app("a"), app("b")]);
        assert_eq!(s.names(), ["a"]);
        // Windows unpins it: the memory goes with it. Pinned again there, it is new again.
        s.sync(&[app("a")]);
        assert!(s.unpinned.is_empty());
        let r = s.sync(&[app("a"), app("b")]);
        assert_eq!(
            (s.names(), r.added),
            (["a", "b"].map(String::from).to_vec(), 1)
        );
    }

    #[test]
    fn a_pin_the_user_added_and_windows_pins_later_becomes_a_synced_pin() {
        let mut s = State {
            pinned: vec![app("a")],
            ..State::default()
        };
        s.sync(&[app("b")]);
        assert_eq!(s.names(), ["b", "a"]);
        s.sync(&[app("b"), app("a")]);
        assert_eq!(s.synced.len(), 2);
        // Unpinned in Windows now, it goes like the others.
        s.sync(&[app("b")]);
        assert_eq!(s.names(), ["b"]);
    }

    #[test]
    fn an_app_known_by_aumid_and_by_path_is_one_pin() {
        let discord = pin(
            Some("com.squirrel.Discord.Discord"),
            Some(r"C:\d\Discord.exe"),
        );
        let mut s = State {
            pinned: vec![discord.clone()],
            ..State::default()
        };
        // Windows lists it by the AUMID only (a record without a file).
        let r = s.sync(&[pin(Some("com.squirrel.Discord.Discord"), None)]);
        assert_eq!((r.added, s.pinned.clone()), (0, vec![discord.clone()]));
        // Then the pin gains a path in Windows: same app, same key family, nothing removed.
        let r = s.sync(&[
            pin(None, Some(r"C:\d\Discord.exe")),
            pin(Some("com.squirrel.Discord.Discord"), None),
        ]);
        assert_eq!((r.added, r.removed, s.pinned.len()), (0, 0, 1));
    }

    #[test]
    fn explorer_by_aumid_matches_a_pin_by_its_image() {
        let mut s = State {
            pinned: vec![pin(None, Some(r"C:\Windows\explorer.exe"))],
            ..State::default()
        };
        let r = s.sync(&[pin(Some("Microsoft.Windows.Explorer"), None)]);
        assert_eq!((r.added, s.pinned.len()), (0, 1));
    }

    #[test]
    fn a_key_that_changed_form_does_not_remove_the_pin() {
        // The last sync knew the app by its path; now Windows lists it with the AUMID and the same path.
        let mut s = State {
            pinned: vec![app("a")],
            synced: vec![r"path:c:\apps\a.exe".into()],
            ..State::default()
        };
        let r = s.sync(&[pin(Some("A.App"), Some(r"C:\apps\a.exe"))]);
        assert_eq!((r.removed, r.added, s.pinned.len()), (0, 0, 1));
        assert_eq!(s.synced, ["aumid:a.app"]);
    }

    #[test]
    fn repeats_and_pins_without_a_target_in_windows_list_are_ignored() {
        let mut s = State::default();
        let r = s.sync(&[app("a"), pin(None, Some(r"c:\APPS\A.exe")), Pin::default()]);
        assert_eq!((r.added, s.pinned.len(), s.synced.len()), (1, 1, 1));
    }

    #[test]
    fn the_file_is_written_once_and_keeps_other_keys() {
        let dir = std::env::temp_dir().join(format!("dbb-pinsync-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let file = dir.join("settings.json");
        dbb_config::atomic_write(&file, r#"{"future": 1, "dock": {"icon_px": 60}}"#).unwrap();

        assert_eq!(
            sync_file(&file, None).unwrap(),
            None,
            "unreadable taskbar: nothing changes"
        );
        assert_eq!(dbb_config::load(&file).unwrap().settings.dock.pinned, []);

        let r = sync_file(&file, Some(&[app("a"), app("b")]))
            .unwrap()
            .unwrap();
        assert_eq!((r.sync.added, r.before.len(), r.after.len()), (2, 0, 2));
        let s = dbb_config::load(&file).unwrap().settings;
        assert_eq!(
            (
                s.dock.pinned.len(),
                s.dock.windows_pins.len(),
                s.dock.pins_imported,
                s.dock.icon_px
            ),
            (2, 2, true, 60)
        );
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(text.contains("\"future\": 1"));

        // The same taskbar again: the file does not change at all.
        let again = sync_file(&file, Some(&[app("a"), app("b")]))
            .unwrap()
            .unwrap();
        assert_eq!(again.sync, Sync::default());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), text);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

//! The launcher's own pins (`docs/start-launcher.md` 6).
//!
//! `launcher.pinned` is a list of its own: absent from the file, the first panel open copies `dock.pinned` once; present,
//! even empty, it is the user's and never copied again. After that the two lists are separate, except through the
//! explicit "Pin to dock" / "Unpin from dock" rows. Every change is one `dbb_config::update` (it re-reads the file, so a
//! stale copy in memory cannot write a second seed), and the lists in memory are the file as it reads back.

use std::path::PathBuf;

use dbb_config::{Pin, Settings};
use dbb_launcher::catalog::Tile;
use dbb_launcher::intent::{PinList, Target};

use super::path::{is_file_path, kind_of, stem_of};
use crate::apps::launch::Target as LaunchTarget;

/// A packaged (UWP/MSIX) AUMID is `<package family>!<app id>`; such an app starts only through its AUMID.
fn is_packaged(aumid: &str) -> bool {
    aumid.contains('!')
}

fn non_empty(s: &Option<String>) -> Option<&str> {
    s.as_deref().map(str::trim).filter(|s| !s.is_empty())
}

/// Whether two pins are the same app (case-insensitive, as Windows paths are). When both have an AUMID, the AUMIDs
/// decide and the paths are not looked at: that is the key a launcher tile has (`app:<aumid>`), and installed web apps
/// (PWAs) of one browser share the browser's proxy executable with AUMIDs of their own. The path decides only when one
/// side has no AUMID. This differs on purpose from `actions::pins::same_app` (the dock's rule: equal AUMIDs or equal
/// paths), which would count two PWAs as one app and drop the second one at "Pin".
fn same_app(a: &Pin, b: &Pin) -> bool {
    let same = |x: &str, y: &str| {
        x.replace('/', "\\")
            .eq_ignore_ascii_case(&y.replace('/', "\\"))
    };
    match (non_empty(&a.aumid), non_empty(&b.aumid)) {
        (Some(x), Some(y)) => same(x, y),
        _ => matches!((non_empty(&a.path), non_empty(&b.path)), (Some(x), Some(y)) if same(x, y)),
    }
}

/// The id a pin is keyed by: its AUMID, else its path.
fn id_of(pin: &Pin) -> Option<&str> {
    let non_empty = |s: &&String| !s.trim().is_empty();
    pin.aumid
        .as_ref()
        .filter(non_empty)
        .or(pin.path.as_ref().filter(non_empty))
        .map(String::as_str)
}

/// The tile of a pin; `None` for a pin with neither an AUMID nor a path. A pin with arguments is started by its path
/// (the tile has no room for arguments; [`Pins::target_for`] adds them back).
pub(super) fn tile_of(pin: &Pin) -> Option<Tile> {
    let id = id_of(pin)?;
    let has_args = pin.args.as_deref().is_some_and(|a| !a.trim().is_empty());
    let launch = match (&pin.aumid, &pin.path) {
        (Some(a), _) if !has_args && !a.trim().is_empty() => Target::AppsFolder(a.clone()),
        (_, Some(p)) if !p.trim().is_empty() => Target::Path(p.clone()),
        _ => Target::AppsFolder(id.to_owned()),
    };
    let name = pin
        .name
        .clone()
        .filter(|n| !n.trim().is_empty())
        .or_else(|| pin.path.as_deref().and_then(stem_of))
        .unwrap_or_else(|| id.to_owned());
    Some(Tile {
        key: format!("app:{id}"),
        name,
        launch,
        admin_path: pin.path.clone().filter(|p| is_file_path(p)),
    })
}

/// The pin a tile stands for: the same app's pin of `existing` as it is (its arguments stay), else one made from the
/// tile like the dock makes it from a running app (a packaged app by AUMID alone, a classic app by AUMID and path).
/// `None` for a tile that opens a URI.
fn pin_of(tile: &Tile, existing: &[Pin]) -> Option<Pin> {
    if let Some(found) = existing
        .iter()
        .find(|p| tile_of(p).is_some_and(|t| t.key == tile.key))
    {
        return Some(found.clone());
    }
    let name = Some(tile.name.clone()).filter(|n| !n.trim().is_empty());
    match &tile.launch {
        Target::AppsFolder(id) => Some(Pin {
            aumid: Some(id.clone()),
            path: if is_packaged(id) {
                None
            } else {
                tile.admin_path.clone()
            },
            args: None,
            name,
        }),
        Target::Path(path) => Some(Pin {
            aumid: None,
            path: Some(path.clone()),
            args: None,
            name,
        }),
        Target::Uri(_) => None,
    }
}

/// Adds `pin` unless the same app is there (`on`), or removes every pin of the same app. Whether the list changed.
fn edit(list: &mut Vec<Pin>, pin: &Pin, on: bool) -> bool {
    if on {
        if list.iter().any(|p| same_app(p, pin)) {
            return false;
        }
        list.push(pin.clone());
        true
    } else {
        let before = list.len();
        list.retain(|p| !same_app(p, pin));
        list.len() != before
    }
}

/// Moves item `from` to place `to` (clamped to the list). Whether the list changed.
fn reorder(list: &mut Vec<Pin>, from: usize, to: usize) -> bool {
    if from >= list.len() {
        return false;
    }
    let to = to.min(list.len() - 1);
    if from == to {
        return false;
    }
    let item = list.remove(from);
    list.insert(to, item);
    true
}

/// The two pin lists as the launcher knows them, and where they are written.
pub(super) struct Pins {
    /// The settings file; `None` when `LOCALAPPDATA` is not set (nothing can be written).
    file: Option<PathBuf>,
    /// The launcher's pins; while `absent`, the copy of the dock's that the first open will write.
    launcher: Vec<Pin>,
    dock: Vec<Pin>,
    /// `launcher.pinned` is not in the file yet.
    absent: bool,
}

impl Pins {
    pub(super) fn new(file: Option<PathBuf>) -> Self {
        Self {
            file,
            launcher: Vec::new(),
            dock: Vec::new(),
            absent: false,
        }
    }

    /// Takes the lists of `settings` (a reload of the file, or what a write read back).
    pub(super) fn apply(&mut self, settings: &Settings) {
        self.dock.clone_from(&settings.dock.pinned);
        match &settings.launcher.pinned {
            Some(own) => {
                self.launcher.clone_from(own);
                self.absent = false;
            }
            None => {
                self.launcher.clone_from(&self.dock);
                self.absent = true;
            }
        }
    }

    /// The first panel open: writes the copy of `dock.pinned` when `launcher.pinned` is absent from the file. The
    /// write re-reads the file and copies only when the key is still absent, so it happens once however often this is
    /// called. A failed write is a `warn` line and is tried again at the next open.
    pub(super) fn seed(&mut self) {
        if !self.absent {
            return;
        }
        self.write("seed", |s| {
            if s.launcher.pinned.is_none() {
                s.launcher.pinned = Some(s.dock.pinned.clone());
            }
        });
    }

    /// The launcher's tiles, in order.
    pub(super) fn tiles(&self) -> Vec<Tile> {
        self.launcher.iter().filter_map(tile_of).collect()
    }

    /// How to start the pin `key` names when it has arguments (a plain tile launch would drop them). With a path the
    /// target is that path and the arguments only: `Target::attempts` tries the AUMID first and gives it no arguments,
    /// so a pin that keeps its AUMID would start without them.
    pub(super) fn target_for(&self, key: &str) -> Option<LaunchTarget> {
        let pin = self
            .launcher
            .iter()
            .find(|p| tile_of(p).is_some_and(|t| t.key == key))?;
        non_empty(&pin.args)?;
        match non_empty(&pin.path) {
            Some(path) => Some(LaunchTarget {
                aumid: None,
                path: Some(path.to_owned()),
                args: pin.args.clone(),
            }),
            None => LaunchTarget::from_pin(pin),
        }
    }

    /// Pins (`on`) or unpins `tile` in `list`. Apps only: a tile whose key is not `app:` (a file, a Settings page, a
    /// Control Panel item, an action) is refused, and so is one that opens a URI.
    pub(super) fn set_pin(&mut self, list: PinList, tile: &Tile, on: bool) {
        if !tile.key.starts_with("app:") {
            log::warn!("pin: a {} tile cannot be pinned", kind_of(&tile.key));
            return;
        }
        let Some(pin) = pin_of(tile, &self.launcher) else {
            log::warn!("pin: an app that opens a URI cannot be pinned");
            return;
        };
        self.write("pin", |s| match list {
            PinList::Launcher => {
                let own = s
                    .launcher
                    .pinned
                    .get_or_insert_with(|| s.dock.pinned.clone());
                edit(own, &pin, on);
            }
            PinList::Dock => {
                edit(&mut s.dock.pinned, &pin, on);
            }
        });
    }

    /// Moves launcher pin `from` to place `to` (the places of the tiles the panel shows: [`Pins::tiles`] leaves out
    /// a pin that has no tile, so a place is turned into the pin's index in the list the same way).
    pub(super) fn move_pin(&mut self, from: usize, to: usize) {
        self.write("move", |s| {
            let own = s
                .launcher
                .pinned
                .get_or_insert_with(|| s.dock.pinned.clone());
            let shown: Vec<usize> = own
                .iter()
                .enumerate()
                .filter_map(|(i, p)| tile_of(p).map(|_| i))
                .collect();
            let Some(&last) = shown.last() else {
                return;
            };
            if let Some(&at) = shown.get(from) {
                reorder(own, at, shown.get(to).copied().unwrap_or(last));
            }
        });
    }

    /// One `dbb_config::update`; the lists in memory become the file as it reads back.
    fn write(&mut self, what: &str, change: impl FnOnce(&mut Settings)) {
        let Some(file) = &self.file else {
            log::warn!("launcher pins ({what}): no settings file (LOCALAPPDATA is not set)");
            return;
        };
        match dbb_config::update(file, change) {
            Ok(saved) => self.apply(&saved),
            Err(e) => log::warn!("launcher pins ({what}) failed: {e}"),
        }
    }
}

#[cfg(test)]
mod tests;

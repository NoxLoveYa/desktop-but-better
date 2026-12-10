//! The open windows the launcher searches (`docs/launcher-extras.md` §2.1): the window list built from the window model
//! and the link of a window to its catalog app (§2.1.2).
//!
//! Nothing here runs by itself. The app calls [`Launcher::window_items`] when the panel opens and on the tracker's turns
//! while it is open (E6), with the model's `switch_list` and the monitors; the list costs one pass over the tracked
//! windows. The reads that touch the system (names, icons, elevation, the processes of a window) go through
//! [`WinEnv`], so the tests bring their own.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use dbb_launcher::catalog::{Catalog, Kind, ProcItem, WinItem};
use dbb_launcher::intent::Target;

use super::commands::Owners;
use super::Launcher;
use crate::apps::launch::Target as LaunchTarget;
use crate::apps::names::Names;
use crate::apps::{AppId, Hwnd, SwitchEntry};
use crate::monitors::MonitorDesc;

/// What building the list reads from the system.
pub(crate) trait WinEnv {
    /// The app's display name (the shared names cache).
    fn app_name(&mut self, id: &AppId, hwnd: Hwnd) -> String;
    /// What draws the app's icon.
    fn icon(&mut self, id: &AppId, hwnd: Hwnd) -> Option<Target>;
    /// Whether the window belongs to a process above our integrity level.
    fn elevated(&mut self, hwnd: Hwnd) -> bool;
    /// The processes that stand for the window: its own, for a packaged app's frame the app's (`kill` counts it there).
    fn pids(&mut self, hwnd: Hwnd) -> Vec<u32>;
}

/// The real reads.
pub(crate) struct SysEnv<'a> {
    pub names: &'a mut Names,
}

/// What the icon worker draws for a running app: its AUMID, else its image.
fn icon_of(target: LaunchTarget) -> Option<Target> {
    target
        .aumid
        .map(Target::AppsFolder)
        .or_else(|| target.path.map(Target::Path))
}

impl WinEnv for SysEnv<'_> {
    fn app_name(&mut self, id: &AppId, hwnd: Hwnd) -> String {
        self.names.name(id, hwnd)
    }

    fn icon(&mut self, id: &AppId, hwnd: Hwnd) -> Option<Target> {
        crate::apps::targets::running_target(id, Some(hwnd)).and_then(icon_of)
    }

    fn elevated(&mut self, hwnd: Hwnd) -> bool {
        crate::apps::admin::is_elevated_window(hwnd)
    }

    fn pids(&mut self, hwnd: Hwnd) -> Vec<u32> {
        crate::actions::force_quit::content_pids(hwnd)
    }
}

/// Which catalog app a window belongs to (§2.1.2), built once per catalog rebuild.
#[derive(Debug, Default)]
pub(super) struct Links {
    /// The identities an app entry starts as (its apps-folder id as an AUMID, its program file), by identity.
    by_id: HashMap<AppId, String>,
    /// The folded display name of an app entry, by name; `None` when two entries share it.
    by_name: HashMap<String, Option<String>>,
}

impl Links {
    pub(super) fn new(catalog: &Catalog) -> Self {
        let mut links = Self::default();
        for entry in catalog.entries.iter().filter(|e| e.kind == Kind::App) {
            let target = LaunchTarget {
                aumid: match &entry.launch {
                    Target::AppsFolder(id) => Some(id.clone()),
                    _ => None,
                },
                path: entry.admin_path.clone(),
                args: None,
            };
            for id in target.app_ids() {
                links.by_id.entry(id).or_insert_with(|| entry.key.clone());
            }
            links
                .by_name
                .entry(entry.folded.text.clone())
                .and_modify(|k| *k = None)
                .or_insert_with(|| Some(entry.key.clone()));
        }
        links
    }

    /// The `app:<id>` key of the catalog app a window of `id` named `app_name` belongs to: by identity, else by the
    /// one app whose display name is the same.
    pub(super) fn key_for(&self, id: &AppId, app_name: &str) -> Option<String> {
        self.by_id.get(id).cloned().or_else(|| {
            self.by_name
                .get(&super::catalog::fold_text(app_name).text)
                .cloned()
                .flatten()
        })
    }
}

/// `"Monitor N"` by device name, N counting the monitors left to right (top to bottom on a tie) from 1. Empty with one
/// monitor: the row says nothing then.
pub(super) fn place_names(monitors: &[MonitorDesc]) -> HashMap<String, String> {
    if monitors.len() < 2 {
        return HashMap::new();
    }
    let mut order: Vec<&MonitorDesc> = monitors.iter().collect();
    order.sort_by_key(|m| (m.rect.left, m.rect.top));
    order
        .into_iter()
        .enumerate()
        .map(|(i, m)| (m.device.clone(), format!("Monitor {}", i + 1)))
        .collect()
}

/// The title a row shows: the window's own, the app's name when it has none.
fn title_or(title: &str, app: &str) -> String {
    let t = title.trim();
    if t.is_empty() { app } else { t }.to_owned()
}

/// The launcher's list of the tracked windows, in the model's order.
pub(super) fn build(
    entries: &[SwitchEntry],
    places: &HashMap<String, String>,
    links: &Links,
    env: &mut dyn WinEnv,
) -> Vec<WinItem> {
    entries
        .iter()
        .map(|e| {
            let app = env.app_name(&e.app, e.hwnd);
            WinItem {
                hwnd: e.hwnd as i64,
                title: title_or(&e.title, &app),
                app_key: links.key_for(&e.app, &app),
                icon: env.icon(&e.app, e.hwnd),
                place: places.get(&e.monitor).cloned().unwrap_or_default(),
                minimized: e.minimized,
                elevated: env.elevated(e.hwnd),
                app,
            }
        })
        .collect()
}

impl Launcher {
    /// The windows for the panel (§2.1.1): `entries` is the model's `switch_list` (the tracker caught up and the titles
    /// read first, as for Alt+Tab). Empty while `launcher.windows` is off. Build it when the panel opens and, while it
    /// is open, on a tracker turn; give it to the session only when it differs from the last one.
    pub(crate) fn window_items(
        &self,
        entries: &[SwitchEntry],
        monitors: &[MonitorDesc],
        env: &mut dyn WinEnv,
    ) -> Vec<WinItem> {
        if !(self.cfg.enabled && self.cfg.windows) {
            return Vec::new();
        }
        build(entries, &place_names(monitors), &self.links, env)
    }
}

/// The least time between two feeds that window-model changes ask for while the panel is open. A window that renames
/// itself many times a second makes one pass over every tracked window (and a read of every title) per gap, not one per
/// change.
pub(crate) const FEED_GAP: Duration = Duration::from_millis(150);

/// What the app last fed the launcher from the window model: the panel's session is given it with the rest of the
/// launcher's data (`panel::link::Data`).
#[derive(Debug, Default)]
pub(super) struct Fed {
    pub(super) windows: Vec<WinItem>,
    pub(super) procs: Option<Vec<ProcItem>>,
    /// A feed that a model change asked for and that waits for its turn ([`Launcher::feed_later`]).
    due: Option<Instant>,
}

impl Launcher {
    /// A model change wants the open panel fed again: the feed is due one [`FEED_GAP`] after the first change since the
    /// last feed, whatever comes in between (it reads the model as it is then, so it covers them all). The app arms its
    /// launcher timer for [`Launcher::deadline`].
    pub(crate) fn feed_later(&mut self, now: Instant) {
        self.fed.due.get_or_insert(now + FEED_GAP);
    }

    /// When the waiting feed is due; `None` when none waits.
    pub(super) fn feed_deadline(&self) -> Option<Instant> {
        self.fed.due
    }

    /// `true` once when the waiting feed is due at `now`: the app feeds now.
    pub(crate) fn take_feed_due(&mut self, now: Instant) -> bool {
        let due = self.fed.due.is_some_and(|at| at <= now);
        if due {
            self.fed.due = None;
        }
        due
    }
}

impl Launcher {
    /// Whether the panel has anything to show from the window model: the windows (`launcher.windows`) or the programs
    /// of the kill mode (`launcher.commands`). The app skips the feed when not.
    pub(crate) fn feeds(&self) -> bool {
        self.cfg.enabled && (self.cfg.windows || self.cmd.on)
    }

    /// Takes the model's windows (`entries`, the model's `switch_list` with the tracker caught up): builds the window
    /// list, and the programs of the kill mode when a listing is held. Call it when the panel opens, on a tracker
    /// turn while it is open, and after [`Launcher::on_data`] said something changed.
    pub(crate) fn feed(
        &mut self,
        entries: &[SwitchEntry],
        monitors: &[MonitorDesc],
        env: &mut dyn WinEnv,
    ) {
        // A feed that waits for its turn is served by this one.
        self.fed.due = None;
        self.fed.windows = self.window_items(entries, monitors, env);
        let owners = if self.cmd.procs.listed() {
            Owners::collect(entries, env)
        } else {
            Owners::default()
        };
        self.fed.procs = self.procs(owners);
    }
}

#[cfg(test)]
mod tests;

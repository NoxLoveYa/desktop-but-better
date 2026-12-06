//! The pure running-apps model: events in, a sorted list of apps and the front app per monitor out (6.2). No
//! `windows` calls and no clock: the caller reads the system, and passes `now` where time matters.
//!
//! Rules in short:
//! - Windows that pass [`Candidate::counts`] are grouped by [`AppId`]. Apps are ordered by when they first got a
//!   window (or were launched) and keep that place while they run.
//! - Inside an app windows are most-recently-active first.
//! - The foreground window is the last one activated; activating anything we do not track clears it.
//! - `HSHELL_FLASH` sets attention on a window that is not the foreground one; activating it clears it.
//! - The front app of a monitor is the most recently active window on that monitor that is not minimised.
//! - `Launch` marks an app that has no window as `starting` until its first window appears or [`STARTING_MS`] pass.

use std::collections::{BTreeSet, HashMap};

use super::{AppId, AppInfo, Delta, Front, Hwnd, Ms, SwitchEntry, WindowInfo, STARTING_MS};

/// Classes of shell windows that are visible and unowned but never get a taskbar button. `Windows.UI.Core.CoreWindow`
/// at top level is a shell host (Start, Search, ShellExperienceHost, TextInputHost, LockApp): a UWP app's CoreWindow is
/// a child of its `ApplicationFrameWindow`, and the hosts uncloak while they are open and would pass the rest of the
/// rule. Decided by class alone: no process lookup, and any future host of that class is covered.
const SHELL_CLASSES: [&str; 5] = [
    "Progman",
    "WorkerW",
    "Shell_TrayWnd",
    "Shell_SecondaryTrayWnd",
    "Windows.UI.Core.CoreWindow",
];

/// What the system says about a top-level window, before the taskbar-button rule.
#[derive(Clone, Debug, Default)]
pub struct Candidate {
    pub visible: bool,
    /// Has an owner window.
    pub owned: bool,
    /// `WS_EX_APPWINDOW`.
    pub appwindow: bool,
    /// `WS_EX_TOOLWINDOW`.
    pub toolwindow: bool,
    /// `WS_EX_NOACTIVATE`.
    pub noactivate: bool,
    /// `DWMWA_CLOAKED` is not 0 (another virtual desktop, a suspended app, a hidden shell window).
    pub cloaked: bool,
    /// One of our own windows.
    pub ours: bool,
    pub class: String,
}

impl Candidate {
    /// The taskbar-button rule ("Managing Taskbar Buttons"): visible, unowned (or `WS_EX_APPWINDOW`), not a tool
    /// window; plus not cloaked, not ours, not a shell window. Two additions that explorer is not documented to
    /// make but we assume it does [U]: `WS_EX_APPWINDOW` wins over `WS_EX_TOOLWINDOW`, and a `WS_EX_NOACTIVATE`
    /// window without `WS_EX_APPWINDOW` (toasts, overlays) gets no button.
    pub fn counts(&self) -> bool {
        if !self.visible
            || self.cloaked
            || self.ours
            || SHELL_CLASSES.contains(&self.class.as_str())
        {
            return false;
        }
        if self.appwindow {
            return true;
        }
        !self.owned && !self.toolwindow && !self.noactivate
    }
}

/// What the model keeps of a window that counts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Facts {
    pub id: AppId,
    pub title: String,
    /// Monitor device name; `None` when it cannot be told (a minimised window): the previous value stays.
    pub monitor: Option<String>,
    pub minimized: bool,
}

/// Input of the model.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    /// A window was looked at again. `Some`: it counts as a taskbar window with these facts (new or changed).
    /// `None`: it is gone or no longer counts (hidden, cloaked, destroyed).
    Seen {
        hwnd: Hwnd,
        facts: Option<Facts>,
    },
    /// A window was destroyed.
    Destroyed(Hwnd),
    /// The foreground window changed (any window; 0 for none).
    Activated(Hwnd),
    /// `HSHELL_FLASH`.
    Flash(Hwnd),
    /// `EVENT_OBJECT_NAMECHANGE`.
    Title {
        hwnd: Hwnd,
        title: String,
    },
    /// The window moved to another monitor (`HSHELL_MONITORCHANGED`, end of a move).
    Monitor {
        hwnd: Hwnd,
        monitor: String,
    },
    Minimized {
        hwnd: Hwnd,
        minimized: bool,
    },
    /// Everything that counts right now, topmost first. Replaces the set of windows.
    Scan(Vec<(Hwnd, Facts)>),
    /// A launch of an app was started (the dock icon should bounce until its first window).
    Launch(AppId),
}

#[derive(Clone, Debug)]
struct Win {
    id: AppId,
    title: String,
    monitor: String,
    minimized: bool,
    attention: bool,
    /// Sequence number of the first sight; kept across `Seen` updates.
    opened: u64,
}

/// What consumers compare to know whether to redraw.
#[derive(Debug, PartialEq, Eq)]
struct Snapshot {
    /// (app, window count, foreground, attention, starting) in dock order.
    dock: Vec<(AppId, usize, bool, bool, bool)>,
    /// (monitor, app, title) of every monitor's front window, by monitor.
    fronts: Vec<(String, AppId, String)>,
}

#[derive(Debug, Default)]
pub struct Model {
    wins: HashMap<Hwnd, Win>,
    /// Tracked windows, most recently active first.
    mru: Vec<Hwnd>,
    foreground: Option<Hwnd>,
    /// App id -> the sequence number of when it first appeared; the dock order.
    order: HashMap<AppId, u64>,
    next_seq: u64,
    /// The next `Win::opened`.
    next_opened: u64,
    /// App id -> the time its `starting` state ends.
    starting: HashMap<AppId, Ms>,
}

impl Model {
    pub fn new() -> Self {
        Self::default()
    }

    /// Applies one event; says what it changed.
    pub fn apply(&mut self, event: Event, now: Ms) -> Delta {
        let before = self.snapshot();
        match event {
            Event::Seen {
                hwnd,
                facts: Some(f),
            } => self.upsert(hwnd, f),
            Event::Seen { hwnd, facts: None } | Event::Destroyed(hwnd) => self.remove(hwnd),
            Event::Activated(hwnd) => self.activate(hwnd),
            Event::Flash(hwnd) => {
                if self.foreground != Some(hwnd) {
                    if let Some(w) = self.wins.get_mut(&hwnd) {
                        w.attention = true;
                    }
                }
            }
            Event::Title { hwnd, title } => {
                if let Some(w) = self.wins.get_mut(&hwnd) {
                    w.title = title;
                }
            }
            Event::Monitor { hwnd, monitor } => {
                if let Some(w) = self.wins.get_mut(&hwnd) {
                    w.monitor = monitor;
                }
            }
            Event::Minimized { hwnd, minimized } => {
                if let Some(w) = self.wins.get_mut(&hwnd) {
                    w.minimized = minimized;
                }
            }
            Event::Scan(list) => self.scan(list),
            Event::Launch(id) => {
                if !self.wins.values().any(|w| w.id == id) {
                    self.touch_order(&id);
                    self.starting.insert(id, now + STARTING_MS);
                }
            }
        }
        Self::diff(&before, &self.snapshot())
    }

    /// Ends every `starting` state whose time is up.
    pub fn expire(&mut self, now: Ms) -> Delta {
        let before = self.snapshot();
        self.starting.retain(|_, deadline| *deadline > now);
        self.prune();
        Self::diff(&before, &self.snapshot())
    }

    /// Ends the `starting` state of these identities now (the launch's first window appeared under another one).
    pub fn stop_starting(&mut self, ids: &[AppId]) -> Delta {
        let before = self.snapshot();
        self.starting.retain(|id, _| !ids.contains(id));
        self.prune();
        Self::diff(&before, &self.snapshot())
    }

    /// When the next `starting` state ends, for a one-shot timer.
    pub fn next_deadline(&self) -> Option<Ms> {
        self.starting.values().copied().min()
    }

    pub fn contains(&self, hwnd: Hwnd) -> bool {
        self.wins.contains_key(&hwnd)
    }

    /// The identity of a tracked window.
    pub fn app_of(&self, hwnd: Hwnd) -> Option<&AppId> {
        self.wins.get(&hwnd).map(|w| &w.id)
    }

    /// The foreground window, if it is one we track.
    #[cfg(test)]
    pub fn foreground(&self) -> Option<Hwnd> {
        self.foreground
    }

    /// `front` (the root owner of the system's foreground window, `0` for none) is a window we track that the model
    /// does not have as the foreground yet: its activation event has not been taken.
    pub fn lags_behind(&self, front: Hwnd) -> bool {
        front != 0 && self.wins.contains_key(&front) && self.foreground != Some(front)
    }

    #[cfg(test)]
    pub fn foreground_app(&self) -> Option<&AppId> {
        self.foreground.and_then(|h| self.app_of(h))
    }

    /// Every running and starting app in dock order.
    pub fn apps(&self) -> Vec<AppInfo> {
        let mut groups: HashMap<&AppId, Vec<WindowInfo>> = HashMap::new();
        for h in &self.mru {
            if let Some(w) = self.wins.get(h) {
                groups
                    .entry(&w.id)
                    .or_default()
                    .push(self.window_info(*h, w));
            }
        }
        let mut out: Vec<(u64, AppInfo)> = self
            .order
            .iter()
            .map(|(id, seq)| {
                let windows = groups.remove(id).unwrap_or_default();
                (*seq, self.app_info(id, windows))
            })
            .collect();
        out.sort_by_key(|(seq, _)| *seq);
        out.into_iter().map(|(_, a)| a).collect()
    }

    /// One app, wherever it is in the list. Only its own windows are built.
    pub fn app(&self, id: &AppId) -> Option<AppInfo> {
        self.order.contains_key(id).then(|| {
            let windows = self
                .mru
                .iter()
                .filter_map(|h| {
                    let w = self.wins.get(h).filter(|w| &w.id == id)?;
                    Some(self.window_info(*h, w))
                })
                .collect();
            self.app_info(id, windows)
        })
    }

    fn window_info(&self, hwnd: Hwnd, w: &Win) -> WindowInfo {
        WindowInfo {
            hwnd,
            title: w.title.clone(),
            monitor: w.monitor.clone(),
            minimized: w.minimized,
            attention: w.attention,
            foreground: self.foreground == Some(hwnd),
            opened: w.opened,
        }
    }

    fn app_info(&self, id: &AppId, windows: Vec<WindowInfo>) -> AppInfo {
        AppInfo {
            id: id.clone(),
            foreground: windows.iter().any(|w| w.foreground),
            attention: windows.iter().any(|w| w.attention),
            starting: self.starting.contains_key(id),
            windows,
        }
    }

    /// The front app of a monitor (device name): its most recently active window that is not minimised.
    pub fn front_on(&self, monitor: &str) -> Option<Front> {
        self.mru.iter().find_map(|h| {
            let w = self.wins.get(h)?;
            (w.monitor == monitor && !w.minimized).then(|| Front {
                app: w.id.clone(),
                hwnd: *h,
                title: w.title.clone(),
            })
        })
    }

    /// The windows of a monitor (device name) that are not minimised, the most recently active first: `front_on` is the
    /// first one. For a reader that must skip a front window that is not on the screen any more (hidden, cloaked).
    pub fn windows_on(&self, monitor: &str) -> Vec<Hwnd> {
        self.mru
            .iter()
            .copied()
            .filter(|h| {
                self.wins
                    .get(h)
                    .is_some_and(|w| w.monitor == monitor && !w.minimized)
            })
            .collect()
    }

    /// Every tracked window, most recently active first, minimised ones in place (the switcher's list).
    pub fn switch_list(&self) -> Vec<SwitchEntry> {
        self.mru
            .iter()
            .filter_map(|h| {
                let w = self.wins.get(h)?;
                Some(SwitchEntry {
                    hwnd: *h,
                    app: w.id.clone(),
                    title: w.title.clone(),
                    monitor: w.monitor.clone(),
                    minimized: w.minimized,
                })
            })
            .collect()
    }

    /// Every tracked window.
    pub fn hwnds(&self) -> Vec<Hwnd> {
        self.wins.keys().copied().collect()
    }

    /// The front window of every monitor that has one: the windows whose title the top bars show.
    pub fn front_windows(&self) -> Vec<Hwnd> {
        let monitors: BTreeSet<&str> = self.wins.values().map(|w| w.monitor.as_str()).collect();
        monitors
            .into_iter()
            .filter_map(|m| self.front_on(m).map(|f| f.hwnd))
            .collect()
    }

    // --- internals ----------------------------------------------------------------------------------------------

    fn touch_order(&mut self, id: &AppId) {
        if !self.order.contains_key(id) {
            self.order.insert(id.clone(), self.next_seq);
            self.next_seq += 1;
        }
    }

    /// Forgets the place of apps that have no window and are not starting.
    fn prune(&mut self) {
        let used: BTreeSet<&AppId> = self.wins.values().map(|w| &w.id).collect();
        let starting = &self.starting;
        self.order
            .retain(|id, _| used.contains(id) || starting.contains_key(id));
    }

    fn upsert(&mut self, hwnd: Hwnd, f: Facts) {
        self.touch_order(&f.id);
        self.starting.remove(&f.id);
        match self.wins.get_mut(&hwnd) {
            Some(w) => {
                w.id = f.id;
                w.title = f.title;
                w.minimized = f.minimized;
                if let Some(m) = f.monitor {
                    w.monitor = m;
                }
            }
            None => {
                self.wins.insert(
                    hwnd,
                    Win {
                        id: f.id,
                        title: f.title,
                        monitor: f.monitor.unwrap_or_default(),
                        minimized: f.minimized,
                        attention: false,
                        opened: self.next_opened,
                    },
                );
                self.next_opened += 1;
                // Not activated yet: behind every window that has been. The activation usually follows at once.
                self.mru.push(hwnd);
            }
        }
        self.prune();
    }

    fn remove(&mut self, hwnd: Hwnd) {
        if self.wins.remove(&hwnd).is_some() {
            self.mru.retain(|h| *h != hwnd);
            if self.foreground == Some(hwnd) {
                self.foreground = None;
            }
            self.prune();
        }
    }

    fn activate(&mut self, hwnd: Hwnd) {
        match self.wins.get_mut(&hwnd) {
            Some(w) => {
                w.attention = false;
                self.foreground = Some(hwnd);
                self.mru.retain(|h| *h != hwnd);
                self.mru.insert(0, hwnd);
            }
            None => self.foreground = None,
        }
    }

    fn scan(&mut self, list: Vec<(Hwnd, Facts)>) {
        let present: BTreeSet<Hwnd> = list.iter().map(|(h, _)| *h).collect();
        let gone: Vec<Hwnd> = self
            .wins
            .keys()
            .copied()
            .filter(|h| !present.contains(h))
            .collect();
        for h in gone {
            self.remove(h);
        }
        for (h, f) in list {
            self.upsert(h, f);
        }
    }

    fn snapshot(&self) -> Snapshot {
        let dock = self
            .apps()
            .into_iter()
            .map(|a| (a.id, a.windows.len(), a.foreground, a.attention, a.starting))
            .collect();
        let monitors: BTreeSet<&str> = self.wins.values().map(|w| w.monitor.as_str()).collect();
        let fronts = monitors
            .into_iter()
            .filter_map(|m| self.front_on(m).map(|f| (m.to_string(), f.app, f.title)))
            .collect();
        Snapshot { dock, fronts }
    }

    fn diff(before: &Snapshot, after: &Snapshot) -> Delta {
        Delta {
            dock: before.dock != after.dock,
            front: before.fronts != after.fronts,
        }
    }
}

#[cfg(test)]
mod tests;

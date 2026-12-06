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

use super::{AppId, AppInfo, Delta, Front, Hwnd, Ms, WindowInfo, STARTING_MS};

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
    pub fn foreground(&self) -> Option<Hwnd> {
        self.foreground
    }

    pub fn foreground_app(&self) -> Option<&AppId> {
        self.foreground.and_then(|h| self.app_of(h))
    }

    /// Every running and starting app in dock order.
    pub fn apps(&self) -> Vec<AppInfo> {
        let mut groups: HashMap<&AppId, Vec<WindowInfo>> = HashMap::new();
        for h in &self.mru {
            if let Some(w) = self.wins.get(h) {
                groups.entry(&w.id).or_default().push(WindowInfo {
                    hwnd: *h,
                    title: w.title.clone(),
                    monitor: w.monitor.clone(),
                    minimized: w.minimized,
                    attention: w.attention,
                    foreground: self.foreground == Some(*h),
                });
            }
        }
        let mut out: Vec<(u64, AppInfo)> = self
            .order
            .iter()
            .map(|(id, seq)| {
                let windows = groups.remove(id).unwrap_or_default();
                let info = AppInfo {
                    id: id.clone(),
                    foreground: windows.iter().any(|w| w.foreground),
                    attention: windows.iter().any(|w| w.attention),
                    starting: self.starting.contains_key(id),
                    windows,
                };
                (*seq, info)
            })
            .collect();
        out.sort_by_key(|(seq, _)| *seq);
        out.into_iter().map(|(_, a)| a).collect()
    }

    /// One app, wherever it is in the list.
    pub fn app(&self, id: &AppId) -> Option<AppInfo> {
        self.apps().into_iter().find(|a| &a.id == id)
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
                    },
                );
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
mod tests {
    use super::*;

    const D1: &str = "\\\\.\\DISPLAY1";
    const D2: &str = "\\\\.\\DISPLAY2";

    fn id(s: &str) -> AppId {
        AppId::from_path(s).unwrap()
    }

    fn facts(app: &str, title: &str, monitor: &str) -> Facts {
        Facts {
            id: id(app),
            title: title.into(),
            monitor: Some(monitor.into()),
            minimized: false,
        }
    }

    fn seen(m: &mut Model, h: Hwnd, app: &str, title: &str, monitor: &str) -> Delta {
        m.apply(
            Event::Seen {
                hwnd: h,
                facts: Some(facts(app, title, monitor)),
            },
            0,
        )
    }

    fn ids(m: &Model) -> Vec<AppId> {
        m.apps().into_iter().map(|a| a.id).collect()
    }

    fn base() -> Candidate {
        Candidate {
            visible: true,
            class: "Notepad".into(),
            ..Default::default()
        }
    }

    #[test]
    fn the_taskbar_button_rule() {
        assert!(base().counts());
        assert!(!Candidate {
            visible: false,
            ..base()
        }
        .counts());
        assert!(!Candidate {
            owned: true,
            ..base()
        }
        .counts());
        assert!(Candidate {
            owned: true,
            appwindow: true,
            ..base()
        }
        .counts());
        assert!(!Candidate {
            toolwindow: true,
            ..base()
        }
        .counts());
        assert!(Candidate {
            toolwindow: true,
            appwindow: true,
            ..base()
        }
        .counts());
        assert!(!Candidate {
            noactivate: true,
            ..base()
        }
        .counts());
        assert!(!Candidate {
            cloaked: true,
            ..base()
        }
        .counts());
        assert!(!Candidate {
            cloaked: true,
            appwindow: true,
            ..base()
        }
        .counts());
        assert!(!Candidate {
            ours: true,
            ..base()
        }
        .counts());
        for class in SHELL_CLASSES {
            assert!(
                !Candidate {
                    class: class.into(),
                    ..base()
                }
                .counts(),
                "{class}"
            );
        }
    }

    #[test]
    fn a_shell_host_corewindow_never_counts_even_when_uncloaked_or_appwindow() {
        // Start / Search / ShellExperienceHost while open: visible, uncloaked, unowned.
        let host = Candidate {
            class: "Windows.UI.Core.CoreWindow".into(),
            ..base()
        };
        assert!(!host.counts());
        assert!(!Candidate {
            appwindow: true,
            ..host.clone()
        }
        .counts());
        // The same window cloaked again (Start closed) does not count either.
        assert!(!Candidate {
            cloaked: true,
            ..host
        }
        .counts());
        // A UWP app's window is its frame.
        assert!(Candidate {
            class: "ApplicationFrameWindow".into(),
            ..base()
        }
        .counts());
    }

    #[test]
    fn windows_of_one_identity_form_one_app_most_recent_first() {
        let mut m = Model::new();
        seen(&mut m, 1, "c:\\a.exe", "one", D1);
        seen(&mut m, 2, "c:\\a.exe", "two", D1);
        seen(&mut m, 3, "c:\\b.exe", "other", D1);
        m.apply(Event::Activated(2), 0);
        let apps = m.apps();
        assert_eq!(apps.len(), 2);
        assert_eq!(apps[0].id, id("c:\\a.exe"));
        assert_eq!(
            apps[0].windows.iter().map(|w| w.hwnd).collect::<Vec<_>>(),
            vec![2, 1]
        );
        assert_eq!(apps[1].windows.len(), 1);
    }

    #[test]
    fn the_app_order_is_first_seen_and_ignores_activation() {
        let mut m = Model::new();
        seen(&mut m, 1, "c:\\a.exe", "", D1);
        seen(&mut m, 2, "c:\\b.exe", "", D1);
        seen(&mut m, 3, "c:\\c.exe", "", D1);
        m.apply(Event::Activated(3), 0);
        m.apply(Event::Activated(2), 0);
        assert_eq!(
            ids(&m),
            vec![id("c:\\a.exe"), id("c:\\b.exe"), id("c:\\c.exe")]
        );
    }

    #[test]
    fn the_last_window_ends_the_app_and_a_return_goes_to_the_end() {
        let mut m = Model::new();
        seen(&mut m, 1, "c:\\a.exe", "", D1);
        seen(&mut m, 2, "c:\\b.exe", "", D1);
        let d = m.apply(Event::Destroyed(1), 0);
        assert!(d.dock);
        assert_eq!(ids(&m), vec![id("c:\\b.exe")]);
        seen(&mut m, 3, "c:\\a.exe", "", D1);
        assert_eq!(ids(&m), vec![id("c:\\b.exe"), id("c:\\a.exe")]);
    }

    #[test]
    fn foreground_follows_activation_and_clears_for_windows_we_do_not_track() {
        let mut m = Model::new();
        seen(&mut m, 1, "c:\\a.exe", "", D1);
        seen(&mut m, 2, "c:\\b.exe", "", D1);
        assert_eq!(m.foreground(), None);
        let d = m.apply(Event::Activated(2), 0);
        assert!(d.dock);
        assert_eq!(m.foreground(), Some(2));
        assert_eq!(m.foreground_app(), Some(&id("c:\\b.exe")));
        assert_eq!(m.apps().iter().filter(|a| a.foreground).count(), 1);
        // Same window again: nothing changes.
        assert!(!m.apply(Event::Activated(2), 0).any());
        // The desktop, or one of our windows.
        assert!(m.apply(Event::Activated(99), 0).dock);
        assert_eq!(m.foreground(), None);
        m.apply(Event::Activated(1), 0);
        m.apply(Event::Destroyed(1), 0);
        assert_eq!(m.foreground(), None);
    }

    #[test]
    fn a_flash_is_attention_until_the_window_is_activated() {
        let mut m = Model::new();
        seen(&mut m, 1, "c:\\a.exe", "", D1);
        seen(&mut m, 2, "c:\\b.exe", "", D1);
        m.apply(Event::Activated(1), 0);
        // The foreground window does not flash.
        assert!(!m.apply(Event::Flash(1), 0).any());
        assert!(m.apply(Event::Flash(2), 0).dock);
        assert!(m.app(&id("c:\\b.exe")).unwrap().attention);
        assert!(!m.app(&id("c:\\a.exe")).unwrap().attention);
        m.apply(Event::Activated(2), 0);
        assert!(!m.app(&id("c:\\b.exe")).unwrap().attention);
        // An unknown window cannot flash.
        assert!(!m.apply(Event::Flash(7), 0).any());
    }

    #[test]
    fn attention_of_a_second_window_survives_until_that_window_is_activated() {
        let mut m = Model::new();
        seen(&mut m, 1, "c:\\a.exe", "", D1);
        seen(&mut m, 2, "c:\\a.exe", "", D1);
        m.apply(Event::Activated(1), 0);
        m.apply(Event::Flash(2), 0);
        assert!(m.app(&id("c:\\a.exe")).unwrap().attention);
        m.apply(Event::Destroyed(2), 0);
        assert!(!m.app(&id("c:\\a.exe")).unwrap().attention);
    }

    #[test]
    fn the_front_windows_are_one_per_monitor() {
        let mut m = Model::new();
        seen(&mut m, 1, "c:\\a.exe", "a", D1);
        seen(&mut m, 2, "c:\\b.exe", "b", D1);
        seen(&mut m, 3, "c:\\c.exe", "c", D2);
        m.apply(Event::Activated(2), 0);
        let mut fronts = m.front_windows();
        fronts.sort_unstable();
        assert_eq!(fronts, [2, 3]);
        assert!(Model::new().front_windows().is_empty());
    }

    #[test]
    fn the_windows_of_a_monitor_come_in_activation_order_without_the_minimised_ones() {
        let mut m = Model::new();
        seen(&mut m, 1, "c:\\a.exe", "a", D1);
        seen(&mut m, 2, "c:\\b.exe", "b", D1);
        seen(&mut m, 3, "c:\\c.exe", "c", D2);
        seen(&mut m, 4, "c:\\d.exe", "d", D1);
        for h in [1, 2, 4] {
            m.apply(Event::Activated(h), 0);
        }
        assert_eq!(m.windows_on(D1), [4, 2, 1]);
        assert_eq!(
            m.windows_on(D1).first().copied(),
            m.front_on(D1).map(|f| f.hwnd),
            "the first is the front window"
        );
        m.apply(
            Event::Minimized {
                hwnd: 4,
                minimized: true,
            },
            0,
        );
        assert_eq!(m.windows_on(D1), [2, 1]);
        assert_eq!(m.windows_on(D2), [3]);
        assert!(m.windows_on("\\\\.\\DISPLAY9").is_empty());
    }

    #[test]
    fn a_title_change_reaches_the_front_only_when_the_window_is_the_front_one() {
        let mut m = Model::new();
        seen(&mut m, 1, "c:\\a.exe", "old", D1);
        seen(&mut m, 2, "c:\\b.exe", "b", D1);
        m.apply(Event::Activated(1), 0);
        let d = m.apply(
            Event::Title {
                hwnd: 2,
                title: "b2".into(),
            },
            0,
        );
        assert_eq!(
            d,
            Delta {
                dock: false,
                front: false
            }
        );
        let d = m.apply(
            Event::Title {
                hwnd: 1,
                title: "new".into(),
            },
            0,
        );
        assert_eq!(
            d,
            Delta {
                dock: false,
                front: true
            }
        );
        assert_eq!(m.front_on(D1).unwrap().title, "new");
        assert_eq!(m.app(&id("c:\\b.exe")).unwrap().windows[0].title, "b2");
        // A title of a window we do not track is ignored.
        assert!(!m
            .apply(
                Event::Title {
                    hwnd: 9,
                    title: "x".into()
                },
                0
            )
            .any());
    }

    #[test]
    fn each_monitor_has_its_own_front_app() {
        let mut m = Model::new();
        seen(&mut m, 1, "c:\\a.exe", "a", D1);
        seen(&mut m, 2, "c:\\b.exe", "b", D2);
        seen(&mut m, 3, "c:\\c.exe", "c", D1);
        m.apply(Event::Activated(2), 0);
        m.apply(Event::Activated(1), 0);
        assert_eq!(m.front_on(D1).unwrap().app, id("c:\\a.exe"));
        assert_eq!(m.front_on(D2).unwrap().app, id("c:\\b.exe"));
        assert_eq!(m.front_on("\\\\.\\DISPLAY9"), None);
        // Activating on one monitor leaves the other one's front alone.
        let d = m.apply(Event::Activated(3), 0);
        assert!(d.front);
        assert_eq!(m.front_on(D1).unwrap().app, id("c:\\c.exe"));
        assert_eq!(m.front_on(D2).unwrap().app, id("c:\\b.exe"));
    }

    #[test]
    fn a_window_that_never_had_the_focus_is_not_the_front_of_its_monitor() {
        // A small always-on-top window (picture in picture) appears on D1 over the maximised app and is never
        // activated; the focus is on D2. D1's front stays the app that was last active there.
        let mut m = Model::new();
        seen(&mut m, 1, "c:\\app.exe", "app", D1);
        seen(&mut m, 2, "c:\\other.exe", "other", D2);
        m.apply(Event::Activated(1), 0);
        m.apply(Event::Activated(2), 0);
        seen(&mut m, 3, "c:\\pip.exe", "pip", D1);
        assert_eq!(m.front_on(D1).unwrap().hwnd, 1);
    }

    #[test]
    fn a_window_moved_to_another_monitor_changes_both_fronts() {
        let mut m = Model::new();
        seen(&mut m, 1, "c:\\a.exe", "a", D1);
        seen(&mut m, 2, "c:\\b.exe", "b", D1);
        m.apply(Event::Activated(2), 0);
        m.apply(Event::Activated(1), 0);
        assert_eq!(m.front_on(D1).unwrap().app, id("c:\\a.exe"));
        let d = m.apply(
            Event::Monitor {
                hwnd: 1,
                monitor: D2.into(),
            },
            0,
        );
        assert!(d.front);
        assert_eq!(m.front_on(D2).unwrap().app, id("c:\\a.exe"));
        assert_eq!(m.front_on(D1).unwrap().app, id("c:\\b.exe"));
    }

    #[test]
    fn a_minimised_window_is_not_the_front_and_keeps_its_monitor() {
        let mut m = Model::new();
        seen(&mut m, 1, "c:\\a.exe", "a", D2);
        seen(&mut m, 2, "c:\\b.exe", "b", D2);
        m.apply(Event::Activated(2), 0);
        m.apply(Event::Activated(1), 0);
        assert_eq!(m.front_on(D2).unwrap().hwnd, 1);
        m.apply(
            Event::Minimized {
                hwnd: 1,
                minimized: true,
            },
            0,
        );
        assert_eq!(m.front_on(D2).unwrap().hwnd, 2);
        // A re-read of a minimised window cannot tell the monitor: it stays.
        m.apply(
            Event::Seen {
                hwnd: 1,
                facts: Some(Facts {
                    monitor: None,
                    minimized: true,
                    ..facts("c:\\a.exe", "a", D1)
                }),
            },
            0,
        );
        assert_eq!(m.app(&id("c:\\a.exe")).unwrap().windows[0].monitor, D2);
        m.apply(
            Event::Minimized {
                hwnd: 2,
                minimized: true,
            },
            0,
        );
        assert_eq!(m.front_on(D2), None);
        m.apply(
            Event::Minimized {
                hwnd: 1,
                minimized: false,
            },
            0,
        );
        assert_eq!(m.front_on(D2).unwrap().hwnd, 1);
    }

    #[test]
    fn a_window_that_stops_counting_leaves_and_returns() {
        let mut m = Model::new();
        seen(&mut m, 1, "c:\\a.exe", "a", D1);
        m.apply(Event::Activated(1), 0);
        // Cloaked: another virtual desktop.
        let d = m.apply(
            Event::Seen {
                hwnd: 1,
                facts: None,
            },
            0,
        );
        assert!(d.dock && d.front);
        assert!(m.apps().is_empty());
        assert_eq!(m.foreground(), None);
        assert!(seen(&mut m, 1, "c:\\a.exe", "a", D1).dock);
        assert_eq!(m.apps().len(), 1);
    }

    #[test]
    fn a_window_whose_identity_changes_moves_to_the_other_app() {
        let mut m = Model::new();
        seen(&mut m, 1, "c:\\host.exe", "x", D1);
        seen(&mut m, 2, "c:\\host.exe", "y", D1);
        seen(&mut m, 1, "c:\\real.exe", "x", D1);
        assert_eq!(ids(&m), vec![id("c:\\host.exe"), id("c:\\real.exe")]);
        seen(&mut m, 2, "c:\\real.exe", "y", D1);
        assert_eq!(ids(&m), vec![id("c:\\real.exe")]);
        assert_eq!(m.app(&id("c:\\real.exe")).unwrap().windows.len(), 2);
    }

    #[test]
    fn a_launch_bounces_until_the_first_window_of_that_identity() {
        let mut m = Model::new();
        let d = m.apply(Event::Launch(id("c:\\a.exe")), 1_000);
        assert!(d.dock);
        let apps = m.apps();
        assert_eq!(apps.len(), 1);
        assert!(apps[0].starting && !apps[0].is_running());
        assert_eq!(m.next_deadline(), Some(1_000 + STARTING_MS));
        // A window of another app does not end it.
        seen(&mut m, 5, "c:\\other.exe", "", D1);
        assert!(m.app(&id("c:\\a.exe")).unwrap().starting);
        let d = seen(&mut m, 6, "c:\\a.exe", "a", D1);
        assert!(d.dock);
        let a = m.app(&id("c:\\a.exe")).unwrap();
        assert!(!a.starting && a.is_running());
        assert_eq!(m.next_deadline(), None);
    }

    #[test]
    fn starting_ends_after_ten_seconds_and_the_empty_app_goes() {
        let mut m = Model::new();
        m.apply(Event::Launch(id("c:\\a.exe")), 100);
        assert!(!m.expire(100 + STARTING_MS - 1).any());
        assert_eq!(m.apps().len(), 1);
        let d = m.expire(100 + STARTING_MS);
        assert!(d.dock);
        assert!(m.apps().is_empty());
        assert_eq!(m.next_deadline(), None);
    }

    #[test]
    fn stopping_a_launch_ends_the_bounce_under_any_of_its_identities() {
        let mut m = Model::new();
        m.apply(Event::Launch(id("c:\\a.exe")), 0);
        assert!(!m.stop_starting(&[id("c:\\b.exe")]).any());
        assert!(m.apps()[0].starting);
        assert!(m.stop_starting(&[id("c:\\b.exe"), id("c:\\a.exe")]).dock);
        assert!(m.apps().is_empty());
        assert_eq!(m.next_deadline(), None);
    }

    #[test]
    fn a_launch_of_a_running_app_does_not_bounce_and_a_second_launch_restarts_the_timer() {
        let mut m = Model::new();
        seen(&mut m, 1, "c:\\a.exe", "", D1);
        assert!(!m.apply(Event::Launch(id("c:\\a.exe")), 0).any());
        assert_eq!(m.next_deadline(), None);
        m.apply(Event::Launch(id("c:\\b.exe")), 0);
        m.apply(Event::Launch(id("c:\\b.exe")), 4_000);
        assert_eq!(m.next_deadline(), Some(4_000 + STARTING_MS));
        // Two starting apps: the nearer deadline first.
        m.apply(Event::Launch(id("c:\\c.exe")), 1_000);
        assert_eq!(m.next_deadline(), Some(1_000 + STARTING_MS));
        assert_eq!(
            ids(&m),
            vec![id("c:\\a.exe"), id("c:\\b.exe"), id("c:\\c.exe")]
        );
    }

    #[test]
    fn a_starting_app_keeps_its_place_when_its_window_arrives() {
        let mut m = Model::new();
        m.apply(Event::Launch(id("c:\\a.exe")), 0);
        seen(&mut m, 1, "c:\\b.exe", "", D1);
        seen(&mut m, 2, "c:\\a.exe", "", D1);
        assert_eq!(ids(&m), vec![id("c:\\a.exe"), id("c:\\b.exe")]);
    }

    #[test]
    fn a_scan_replaces_the_set_and_keeps_what_is_known() {
        let mut m = Model::new();
        seen(&mut m, 1, "c:\\a.exe", "a", D1);
        seen(&mut m, 2, "c:\\b.exe", "b", D1);
        m.apply(Event::Activated(2), 0);
        let scan = vec![
            (3, facts("c:\\c.exe", "c", D1)),
            (2, facts("c:\\b.exe", "b2", D1)),
        ];
        let d = m.apply(Event::Scan(scan), 0);
        assert!(d.dock);
        assert_eq!(ids(&m), vec![id("c:\\b.exe"), id("c:\\c.exe")]);
        assert_eq!(m.foreground(), Some(2));
        assert_eq!(m.app(&id("c:\\b.exe")).unwrap().windows[0].title, "b2");
        assert!(!m.contains(1));
    }

    #[test]
    fn a_scan_lists_topmost_first_so_the_topmost_window_is_the_most_recent() {
        let mut m = Model::new();
        let scan = vec![
            (1, facts("c:\\a.exe", "top", D1)),
            (2, facts("c:\\a.exe", "below", D1)),
        ];
        m.apply(Event::Scan(scan), 0);
        assert_eq!(m.front_on(D1).unwrap().title, "top");
        assert_eq!(
            m.apps()[0]
                .windows
                .iter()
                .map(|w| w.hwnd)
                .collect::<Vec<_>>(),
            vec![1, 2]
        );
    }

    #[test]
    fn repeated_identical_events_change_nothing() {
        let mut m = Model::new();
        seen(&mut m, 1, "c:\\a.exe", "a", D1);
        m.apply(Event::Activated(1), 0);
        assert!(!seen(&mut m, 1, "c:\\a.exe", "a", D1).any());
        assert!(!m
            .apply(
                Event::Seen {
                    hwnd: 5,
                    facts: None
                },
                0
            )
            .any());
        assert!(!m.apply(Event::Destroyed(5), 0).any());
        assert!(!m
            .apply(
                Event::Monitor {
                    hwnd: 1,
                    monitor: D1.into()
                },
                0
            )
            .any());
    }
}

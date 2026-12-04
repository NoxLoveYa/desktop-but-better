//! [`ThumbTracker`]: keeps the thumbnails of the mirror window in step with the desktop, on the
//! WinEvent thread ([`WinEventWatcher`](super::win_events::WinEventWatcher)).
//!
//! Every structural event rebuilds the window list (cheap: an `EnumWindows` and a diff); a
//! location change of a window already in the set only updates its two rectangles. Nothing runs
//! between events.
//!
//! The source on the UI thread talks to the tracker with commands posted to the hook thread
//! ([`Command`]) and with [`TrackerShared`]: the region the tracker lays out for, counters, and
//! an acknowledgement counter for the commands the source waits on.

use std::{
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Condvar, Mutex,
    },
    time::Duration,
};

use super::{
    geometry::{Rect, Region},
    thumbs::ThumbSet,
    win_events::{Event, Kind},
    windows_set::{behind, reach, window_rect},
};

/// Commands posted to the tracker's thread.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    /// The z-order may have changed (the glass was raised): rebuild the list.
    Rebuild = 1,
    /// The region in [`TrackerShared::region`] changed. Acknowledged.
    Region = 2,
    /// Option B: drop every thumbnail and ignore window events until [`Resume`](Self::Resume).
    /// Acknowledged.
    Pause = 3,
    /// Leave option B: register the thumbnails again. Acknowledged.
    Resume = 4,
}

impl Command {
    /// The value posted with `WinEventWatcher::post`.
    pub fn code(self) -> usize {
        self as usize
    }

    fn from_code(code: usize) -> Option<Self> {
        Some(match code {
            1 => Self::Rebuild,
            2 => Self::Region,
            3 => Self::Pause,
            4 => Self::Resume,
            _ => return None,
        })
    }
}

/// Counters the tracker keeps.
#[derive(Debug, Default)]
pub struct TrackerStats {
    /// Window list rebuilds.
    pub rebuilds: AtomicU64,
    /// Thumbnails registered by them.
    pub registered: AtomicU64,
    /// Location changes applied as two rectangles.
    pub moves: AtomicU64,
    /// Location changes of windows that do not reach the region.
    pub ignored_moves: AtomicU64,
}

/// What the tracker shares with the source on the UI thread.
pub struct TrackerShared {
    /// The region to lay out for; read by the tracker on [`Command::Region`].
    pub region: Mutex<Region>,
    /// Counters.
    pub stats: TrackerStats,
    /// Count of acknowledged commands (`Region`, `Pause`, `Resume`) the tracker has finished.
    ack: (Mutex<u64>, Condvar),
}

impl TrackerShared {
    /// State for a tracker that starts with `region`.
    pub fn new(region: Region) -> Self {
        Self {
            region: Mutex::new(region),
            stats: TrackerStats::default(),
            ack: (Mutex::new(0), Condvar::new()),
        }
    }

    /// Waits until `count` acknowledged commands are done (at most `timeout`).
    pub fn wait_ack(&self, count: u64, timeout: Duration) -> bool {
        let guard = self.ack.0.lock().unwrap_or_else(|p| p.into_inner());
        let (guard, _) = self
            .ack
            .1
            .wait_timeout_while(guard, timeout, |done| *done < count)
            .unwrap_or_else(|p| p.into_inner());
        *guard >= count
    }

    fn acknowledge(&self) {
        *self.ack.0.lock().unwrap_or_else(|p| p.into_inner()) += 1;
        self.ack.1.notify_all();
    }
}

/// The WinEvent handler: owns the thumbnails.
pub struct ThumbTracker {
    set: ThumbSet,
    mirror: isize,
    own: Vec<isize>,
    shared: Arc<TrackerShared>,
    /// Option B: no thumbnails, events ignored.
    paused: bool,
}

impl ThumbTracker {
    /// A tracker for the mirror window `mirror` (`HWND` as an integer) that covers `region`.
    /// `own` are windows of ours that are never part of the backdrop. It builds the first list
    /// at once.
    pub fn new(mirror: isize, own: Vec<isize>, region: Region, shared: Arc<TrackerShared>) -> Self {
        let mut t = Self {
            set: ThumbSet::new(mirror, region),
            mirror,
            own,
            shared,
            paused: false,
        };
        t.rebuild();
        t
    }

    fn rebuild(&mut self) {
        let list = behind(self.mirror, self.set.region(), &self.own);
        let registered = self.set.apply(&list);
        let s = &self.shared.stats;
        s.rebuilds.fetch_add(1, Ordering::Relaxed);
        s.registered.fetch_add(registered as u64, Ordering::Relaxed);
    }

    /// Handles one event of the hook thread.
    pub fn handle(&mut self, event: Event) {
        match event {
            Event::Command(code) => self.command(code),
            Event::Window { .. } if self.paused => {}
            Event::Window { kind, hwnd } => {
                if self.own.contains(&hwnd) || hwnd == self.mirror {
                    return;
                }
                // A window that was hidden for having no content may have some now.
                self.set.recheck(hwnd);
                if kind.is_structural() {
                    self.rebuild();
                } else if kind == Kind::Location {
                    self.on_location(hwnd);
                }
            }
        }
    }

    fn command(&mut self, code: usize) {
        match Command::from_code(code) {
            Some(Command::Rebuild) if !self.paused => self.rebuild(),
            Some(Command::Region) => {
                let region = *self.shared.region.lock().unwrap_or_else(|p| p.into_inner());
                self.set.set_region(region);
                if !self.paused {
                    self.rebuild();
                }
                self.shared.acknowledge();
            }
            Some(Command::Pause) => {
                self.paused = true;
                self.set.clear();
                self.shared.acknowledge();
            }
            Some(Command::Resume) => {
                self.paused = false;
                self.rebuild();
                self.shared.acknowledge();
            }
            Some(Command::Rebuild) | None => {}
        }
    }

    fn on_location(&mut self, h: isize) {
        let Some(rect) = window_rect(h) else {
            return;
        };
        let clip: Rect = self.set.region().rect();
        // The shadow counts as part of the window.
        let touches = reach(h, rect).intersect(&clip).is_some();
        if self.set.contains(h) {
            // Still touching the region: two rectangles. Otherwise the list changes.
            if touches {
                self.set.move_window(h, rect);
                self.shared.stats.moves.fetch_add(1, Ordering::Relaxed);
            } else {
                self.rebuild();
            }
        } else if touches {
            // A window that was elsewhere now reaches the region.
            self.rebuild();
        } else {
            self.shared.stats.ignored_moves.fetch_add(1, Ordering::Relaxed);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_codes_round_trip_and_unknown_codes_are_ignored() {
        for c in [Command::Rebuild, Command::Region, Command::Pause, Command::Resume] {
            assert_eq!(Command::from_code(c.code()), Some(c));
        }
        assert_eq!(Command::from_code(0), None);
        assert_eq!(Command::from_code(99), None);
    }

    #[test]
    fn waiting_for_an_acknowledgement_times_out_and_then_succeeds() {
        let shared = TrackerShared::new(Region { x: 0, y: 0, w: 10, h: 10 });
        assert!(!shared.wait_ack(1, Duration::from_millis(5)));
        shared.acknowledge();
        assert!(shared.wait_ack(1, Duration::from_millis(5)));
        assert!(!shared.wait_ack(2, Duration::from_millis(5)));
    }

    #[test]
    fn pause_and_resume_are_acknowledged_without_a_mirror_window() {
        // Mirror handle 1 is not in the z-order: every rebuild finds an empty list.
        let region = Region { x: 0, y: 0, w: 100, h: 50 };
        let shared = Arc::new(TrackerShared::new(region));
        let mut tracker = ThumbTracker::new(1, vec![], region, shared.clone());
        tracker.handle(Event::Command(Command::Pause.code()));
        assert!(tracker.paused);
        // Window events are ignored while paused.
        tracker.handle(Event::Window { kind: Kind::Show, hwnd: 5 });
        assert_eq!(shared.stats.rebuilds.load(Ordering::Relaxed), 1);
        tracker.handle(Event::Command(Command::Resume.code()));
        assert!(!tracker.paused);
        assert_eq!(shared.stats.rebuilds.load(Ordering::Relaxed), 2);
        assert!(shared.wait_ack(2, Duration::from_millis(5)));
    }

    #[test]
    fn a_region_command_takes_the_new_region_and_is_acknowledged() {
        let region = Region { x: 0, y: 0, w: 100, h: 50 };
        let shared = Arc::new(TrackerShared::new(region));
        let mut tracker = ThumbTracker::new(1, vec![], region, shared.clone());
        let moved = Region { x: 10, y: 20, w: 200, h: 60 };
        *shared.region.lock().unwrap() = moved;
        tracker.handle(Event::Command(Command::Region.code()));
        assert_eq!(tracker.set.region(), moved);
        assert!(shared.wait_ack(1, Duration::from_millis(5)));
    }

    #[test]
    fn events_of_our_own_windows_change_nothing() {
        let region = Region { x: 0, y: 0, w: 100, h: 50 };
        let shared = Arc::new(TrackerShared::new(region));
        let mut tracker = ThumbTracker::new(1, vec![7], region, shared.clone());
        tracker.handle(Event::Window { kind: Kind::Show, hwnd: 7 });
        tracker.handle(Event::Window { kind: Kind::Reorder, hwnd: 1 });
        assert_eq!(shared.stats.rebuilds.load(Ordering::Relaxed), 1);
        // A structural event of another window rebuilds.
        tracker.handle(Event::Window { kind: Kind::Show, hwnd: 8 });
        assert_eq!(shared.stats.rebuilds.load(Ordering::Relaxed), 2);
    }
}

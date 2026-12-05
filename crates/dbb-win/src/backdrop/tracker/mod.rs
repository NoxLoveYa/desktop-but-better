//! [`ThumbTracker`]: keeps the thumbnails of the mirror window in step with the desktop, and plays
//! DWM's window animations on them, on the WinEvent thread
//! ([`WinEventWatcher`](super::win_events::WinEventWatcher), asleep in `GetMessageW`).
//!
//! * a structural event rebuilds the window list (an `EnumWindows` and a diff);
//! * a location change of a window already in the set only lays its thumbnail out again;
//! * **the first show of a framed window** (a window never seen shown), **a hide** and **a destroy**
//!   of a window in the set start an animation when the options allow it
//!   ([`AnimOptions`](super::anim::settings::AnimOptions)): the thumbnail of a window that opens is
//!   laid out scaled and faded from the first frame; the thumbnail of a window that leaves stays
//!   registered in its old slot of the z-order until the animation is over
//!   ([`merge_exiting`](exit::merge_exiting)). A rebuild that would register such a thumbnail again (a
//!   z-order change under it: closing the foreground window activates the next one) is held back
//!   until the last exit animation is over (`dirty`): DWM refuses a destroyed window. An app cloak
//!   (`DWM_CLOAKED_APP`) is not an exit: DWM's behaviour for it is not measured;
//! * while an animation runs, the clock thread ([`AnimClock`]) posts [`Command::Tick`] once per
//!   compositor frame (at most the glass's frame cap), and the tick handler lays the animated
//!   thumbnails out for the time the next frame shows. The clock is parked when the last animation
//!   ends: nothing runs between events.
//!
//! The source on the UI thread talks to the tracker with commands posted to the hook thread
//! ([`Command`]) and with [`TrackerShared`]: the region the tracker lays out for, counters, and an
//! acknowledgement counter for the commands the source waits on.
//!
//! Pieces: `animate` (starting and ticking animations, location changes), [`exit`] (the pure rules
//! for leaving windows), [`stats`] (the shared state).

mod animate;
mod command;
mod events;
pub mod exit;
mod stats;

use std::{
    collections::{HashMap, HashSet},
    sync::{atomic::Ordering, Arc},
    time::Instant,
};

use windows::Win32::{
    System::Threading::{
        GetCurrentThread, GetCurrentThreadId, SetThreadPriority, THREAD_PRIORITY_HIGHEST,
    },
    UI::WindowsAndMessaging::{IsIconic, IsZoomed},
};

pub use command::Command;
pub use stats::{TrackerShared, TrackerStats};

use super::{
    anim::{
        clock::{AnimClock, ClockShared},
        settings,
        Animator, Kind as AnimKind,
    },
    fidelity::hwnd,
    geometry::Region,
    options::MirrorOptions,
    thumbs::{Posing, ThumbSet},
    win_events::Event,
    windows_set::{self, behind, frame_bounds, Rules},
};
use crate::clock::{qpc_100ns, thread_cycles};

fn is_iconic(h: isize) -> bool {
    // SAFETY: a plain call with a handle by value; a stale handle gives false.
    unsafe { IsIconic(hwnd(h)) }.as_bool()
}

fn is_zoomed(h: isize) -> bool {
    // SAFETY: a plain call with a handle by value; a stale handle gives false.
    unsafe { IsZoomed(hwnd(h)) }.as_bool()
}

/// The WinEvent handler: owns the thumbnails.
pub struct ThumbTracker {
    set: ThumbSet,
    mirror: isize,
    own: Vec<isize>,
    shared: Arc<TrackerShared>,
    options: MirrorOptions,
    /// One compositor frame, in milliseconds.
    frame_ms: f64,
    /// Option B: no thumbnails, events ignored.
    paused: bool,
    animator: Animator,
    /// Windows that have been shown (or existed when the tracker started): the first show of a
    /// window not in it is an "open"; a window that is shown again after a hide is not animated by
    /// DWM. Forgotten on `Destroy`, so a reused window handle is new again.
    seen: HashSet<isize>,
    /// Every window below the mirror at the last rebuild, bottom to top (what an exit animation
    /// goes above).
    order: Vec<isize>,
    /// The last window rectangle seen of every top-level window that is not minimised (the
    /// rectangle a minimise starts from, and the one a maximise or a restore-down comes from: by the
    /// time the event reaches the hook the window is already in its new place).
    rects: HashMap<isize, super::geometry::Rect>,
    /// The visible frame (`DWMWA_EXTENDED_FRAME_BOUNDS`) at the same moment as `rects`: the
    /// maximise and restore-down morphs run on it.
    visibles: HashMap<isize, super::geometry::Rect>,
    /// Windows that are maximised (`IsZoomed`): a change of that, outside a move or size loop, is a
    /// maximise or a restore-down.
    zoomed: HashSet<isize>,
    /// Windows in a move or size loop (a window dragged off its maximised state is not animated).
    sizing: HashSet<isize>,
    /// When the hook callback of the window event being handled was entered
    /// ([`qpc_100ns`] units), 0 before the first: the time a minimise found by a rebuild counts from.
    event_at: i64,
    /// A rebuild was held back because it would have registered the thumbnail of a leaving window
    /// again (see [`rebuild`](Self::rebuild)): made when the last exit animation is over.
    dirty: bool,
    clock: Option<AnimClock>,
    clock_state: Option<Arc<ClockShared>>,
}

impl ThumbTracker {
    /// A tracker for the mirror window `mirror` (`HWND` as an integer) that covers `region`, on a
    /// display with `refresh_hz`. `own` are windows of ours that are never part of the backdrop.
    /// Builds the first list at once. Must be called on the thread that will handle the events (the
    /// clock posts its ticks to it).
    pub fn new(
        mirror: isize,
        own: Vec<isize>,
        region: Region,
        shared: Arc<TrackerShared>,
        options: MirrorOptions,
        refresh_hz: u32,
    ) -> Self {
        settings::refresh();
        // The animation ticks arrive here as messages and each one is a frame of animation: the
        // thread must run as soon as the clock posts it, also while the machine is busy. It sleeps
        // in `GetMessageW` between events, so the priority costs nothing.
        // SAFETY: the pseudo handle of the current thread is always valid.
        let _ = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST) };
        let frame_ms = settings::frame_ms(refresh_hz);
        // SAFETY: no preconditions.
        let thread_id = unsafe { GetCurrentThreadId() };
        let clock = match AnimClock::start(thread_id, Command::Tick.code(), options.anim.fps_cap, frame_ms) {
            Ok(c) => Some(c),
            Err(e) => {
                *shared.clock_error.lock().unwrap_or_else(|p| p.into_inner()) = Some(e.to_string());
                None
            }
        };
        let clock_state = clock.as_ref().map(AnimClock::shared);
        *shared.clock.lock().unwrap_or_else(|p| p.into_inner()) = clock_state.clone();
        let mut t = Self {
            set: ThumbSet::new(mirror, region, options.shadows),
            mirror,
            own,
            shared,
            options,
            frame_ms,
            paused: false,
            animator: Animator::new(frame_ms),
            seen: HashSet::new(),
            order: Vec::new(),
            rects: HashMap::new(),
            visibles: HashMap::new(),
            zoomed: HashSet::new(),
            sizing: HashSet::new(),
            event_at: 0,
            dirty: false,
            clock,
            clock_state,
        };
        t.seed();
        t.rebuild();
        *t.shared.laid_out.lock().unwrap_or_else(|p| p.into_inner()) = region;
        t
    }

    /// What is known of the windows that exist now: they have been shown, where they are, which
    /// are maximised.
    fn seed(&mut self) {
        let all = windows_set::top_level_windows();
        self.seen = all.iter().copied().collect();
        self.rects.clear();
        self.visibles.clear();
        self.zoomed.clear();
        self.sizing.clear();
        for h in all {
            if !is_iconic(h) {
                self.remember_rects(h);
            }
            if is_zoomed(h) {
                self.zoomed.insert(h);
            }
        }
    }

    /// Remembers the rectangle and the visible frame window `h` has now.
    fn remember_rects(&mut self, h: isize) {
        if let Some(r) = windows_set::window_rect(h) {
            self.rects.insert(h, r);
            self.visibles.insert(h, frame_bounds(h).unwrap_or(r));
        }
    }

    fn region(&self) -> Region {
        self.set.region()
    }

    /// The time the next change shows: now plus the lead.
    fn frame_time(&self) -> i64 {
        qpc_100ns() + self.options.anim.lead_100ns(self.frame_ms)
    }

    /// Makes the list of windows behind the region the one that is registered.
    pub fn rebuild(&mut self) {
        let at = self.frame_time();
        let animator = &self.animator;
        let animating = |h: isize| animator.get(h).is_some();
        let include = self.options.window_filter.as_ref().map(|f| &**f as &dyn Fn(isize) -> bool);
        let rules = Rules {
            animating: &animating,
            occlusion_cull: self.options.occlusion_cull,
            shadows: self.options.shadows,
            include,
        };
        let found = behind(self.mirror, self.region(), &self.own, &rules);
        let mut list = found.entries;
        // A window whose zoom state changed is announced by a location change that comes after the
        // structural events (the reorder and the foreground change of the call): until it arrives
        // the window keeps the rectangle it had, because DWM still shows it there (a maximise
        // changes nothing visible for 95 ms) and the list would put its thumbnail at the new one a
        // frame early.
        if self.options.anim.active() && self.options.anim.kinds.morphs() {
            for e in &mut list {
                if is_zoomed(e.hwnd) != self.zoomed.contains(&e.hwnd)
                    && !self.sizing.contains(&e.hwnd)
                    && self.animator.get(e.hwnd).is_none()
                {
                    if let Some(&old) = self.rects.get(&e.hwnd) {
                        e.rect = old;
                    }
                }
            }
        }
        // A minimise is announced after the window is already minimised (the first event is the
        // reorder that sends it to the bottom of the z-order, ahead of `MINIMIZESTART`): a
        // registered window that is minimised now and not in the list starts its animation here,
        // with the order it had before (a minimised window is at the bottom of the new one).
        let minimised: Vec<isize> = self
            .set
            .windows()
            .filter(|&h| {
                self.animator.get(h).is_none()
                    && !list.iter().any(|e| e.hwnd == h)
                    && is_iconic(h)
            })
            .collect();
        if !minimised.is_empty() {
            let now = qpc_100ns();
            let at = if now - self.event_at < 500_000 { self.event_at } else { now };
            for h in minimised {
                self.begin(AnimKind::Minimize, h, at);
            }
        }
        self.order = found.order;
        exit::merge_exiting(&mut list, self.animator.exiting());
        // A z-order change under a leaving window (closing the foreground window activates the
        // next one) makes the diff unregister it and register it again: DWM refuses a destroyed
        // window and the fade is gone. The list waits for the end of the exit animations (the
        // thumbnails keep their poses meanwhile; a window that opens or moves in that time shows
        // when they are over).
        if self.set.would_drop_leaving(&list, |h| self.animator.is_exiting(h)) {
            self.dirty = true;
            self.sync_clock();
            return;
        }
        self.dirty = false;
        let registered = self.set.apply(&list, &Posing::at(&self.animator, at));
        let s = &self.shared.stats;
        s.rebuilds.fetch_add(1, Ordering::Relaxed);
        s.registered.fetch_add(registered as u64, Ordering::Relaxed);
        s.thumbs.store(self.set.len(), Ordering::Relaxed);
        *self.shared.last_list.lock().unwrap_or_else(|p| p.into_inner()) = list;
        self.sync_clock();
    }

    /// The clock runs exactly while an animation does.
    fn sync_clock(&self) {
        if let Some(c) = &self.clock {
            c.set_running(!self.animator.is_empty() && !self.paused);
        }
    }

    /// Handles one event of the hook thread.
    pub fn handle(&mut self, event: Event) {
        let started = Instant::now();
        let cycles = thread_cycles();
        self.dispatch(event, started);
        let s = &self.shared.stats;
        s.busy_ns.fetch_add(started.elapsed().as_nanos() as u64, Ordering::Relaxed);
        s.busy_cycles
            .fetch_add(thread_cycles().saturating_sub(cycles), Ordering::Relaxed);
    }

    fn dispatch(&mut self, event: Event, started: Instant) {
        match event {
            Event::Command(code) => self.command(code, started),
            Event::Window { .. } if self.paused => {}
            Event::Window { kind, hwnd, at } => {
                if self.own.contains(&hwnd) || hwnd == self.mirror {
                    return;
                }
                self.event_at = at;
                self.on_window(kind, hwnd, at);
            }
        }
    }

    fn command(&mut self, code: usize, started: Instant) {
        match Command::from_code(code) {
            Some(Command::Rebuild) if !self.paused => self.rebuild(),
            Some(Command::Tick) => {
                if let Some(c) = &self.clock_state {
                    c.pending.store(false, Ordering::SeqCst);
                }
                if !self.paused {
                    self.on_tick();
                }
                let s = &self.shared.stats;
                s.ticks.fetch_add(1, Ordering::Relaxed);
                s.tick_ns.fetch_add(started.elapsed().as_nanos() as u64, Ordering::Relaxed);
            }
            Some(Command::Region) => {
                let region = *self.shared.region.lock().unwrap_or_else(|p| p.into_inner());
                self.set.set_region(region);
                if !self.paused {
                    self.rebuild();
                }
                *self.shared.laid_out.lock().unwrap_or_else(|p| p.into_inner()) = region;
                self.shared.acknowledge();
            }
            Some(Command::Pause) => {
                self.paused = true;
                self.dirty = false;
                self.animator.clear();
                self.set.clear();
                self.shared.stats.thumbs.store(0, Ordering::Relaxed);
                self.sync_clock();
                self.shared.acknowledge();
            }
            Some(Command::Resume) => {
                self.paused = false;
                // Events were not looked at while paused: the handle of a window that was
                // destroyed meanwhile must not stay in `seen` (it may be reused), and one created
                // meanwhile must not count as new.
                self.seed();
                self.rebuild();
                self.shared.acknowledge();
            }
            Some(Command::Rebuild) | None => {}
        }
    }
}

impl Drop for ThumbTracker {
    fn drop(&mut self) {
        // The clock first: it must not post to a thread that is about to end.
        self.clock = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::win_events::Kind;

    fn options(enabled: bool) -> MirrorOptions {
        let mut o = MirrorOptions::default();
        o.anim.enabled = enabled;
        o
    }

    fn tracker(own: Vec<isize>, region: Region) -> (ThumbTracker, Arc<TrackerShared>) {
        let shared = Arc::new(TrackerShared::new(region));
        // Mirror handle 1 is not in the z-order: every rebuild finds an empty list.
        (ThumbTracker::new(1, own, region, shared.clone(), options(true), 60), shared)
    }

    #[test]
    fn pause_and_resume_are_acknowledged_without_a_mirror_window() {
        let region = Region { x: 0, y: 0, w: 100, h: 50 };
        let (mut tracker, shared) = tracker(vec![], region);
        tracker.handle(Event::Command(Command::Pause.code()));
        assert!(tracker.paused);
        // Window events are ignored while paused.
        tracker.handle(Event::Window { kind: Kind::Show, hwnd: 5, at: 0 });
        assert_eq!(shared.stats.rebuilds.load(Ordering::Relaxed), 1);
        tracker.handle(Event::Command(Command::Resume.code()));
        assert!(!tracker.paused);
        assert_eq!(shared.stats.rebuilds.load(Ordering::Relaxed), 2);
        assert!(shared.wait_ack(2, std::time::Duration::from_millis(5)));
    }

    #[test]
    fn a_region_command_takes_the_new_region_and_is_acknowledged() {
        let region = Region { x: 0, y: 0, w: 100, h: 50 };
        let (mut tracker, shared) = tracker(vec![], region);
        let moved = Region { x: 10, y: 20, w: 200, h: 60 };
        *shared.region.lock().unwrap() = moved;
        tracker.handle(Event::Command(Command::Region.code()));
        assert_eq!(tracker.set.region(), moved);
        assert_eq!(*shared.laid_out.lock().unwrap(), moved, "the capture tags its frames with the new region");
        assert!(shared.wait_ack(1, std::time::Duration::from_millis(5)));
    }

    #[test]
    fn events_of_our_own_windows_change_nothing() {
        let region = Region { x: 0, y: 0, w: 100, h: 50 };
        let (mut tracker, shared) = tracker(vec![7], region);
        tracker.handle(Event::Window { kind: Kind::Show, hwnd: 7, at: 0 });
        tracker.handle(Event::Window { kind: Kind::Reorder, hwnd: 1, at: 0 });
        assert_eq!(shared.stats.rebuilds.load(Ordering::Relaxed), 1);
        // A structural event of another window rebuilds.
        tracker.handle(Event::Window { kind: Kind::Show, hwnd: 8, at: 0 });
        assert_eq!(shared.stats.rebuilds.load(Ordering::Relaxed), 2);
    }

    #[test]
    fn a_window_that_is_gone_never_starts_an_animation() {
        let region = Region { x: 0, y: 0, w: 100, h: 50 };
        let (mut tracker, shared) = tracker(vec![], region);
        // The handle 9 does not exist: it is not drawn, so its first show is not an open.
        tracker.handle(Event::Window { kind: Kind::Show, hwnd: 9, at: qpc_100ns() });
        tracker.handle(Event::Window { kind: Kind::Destroy, hwnd: 9, at: qpc_100ns() });
        assert_eq!(shared.stats.opens.load(Ordering::Relaxed), 0);
        assert!(tracker.animator.is_empty());
    }
}

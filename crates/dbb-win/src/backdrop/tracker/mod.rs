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
        latency::{LatencyConfig, LatencyEstimate},
        settings, Animator, Kind as AnimKind,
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
    /// The process whose windows are all left out (`MirrorOptions::skip_own_process`).
    skip_process: Option<u32>,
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
    /// The landing latency of this mirror, measured with `shared.probe` (see `animate::on_tick`). A new
    /// tracker starts without one.
    estimate: LatencyEstimate,
    /// `(tick_at, posted_at)` of the tick whose probe sample has not been taken yet.
    last_arm: Option<(i64, i64)>,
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
        let clock = match AnimClock::start(
            thread_id,
            Command::Tick.code(),
            options.anim.fps_cap,
            frame_ms,
        ) {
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
            skip_process: options.skip_own_process.then(std::process::id),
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
            estimate: LatencyEstimate::new(LatencyConfig::default()),
            last_arm: None,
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

    /// The lead in 100 ns: fixed, or the landing estimate plus the offset (`Lead`).
    fn lead_100ns(&self) -> i64 {
        self.options
            .anim
            .lead_100ns(self.frame_ms, self.estimate.current())
    }

    /// The time the next change shows: now plus the lead.
    fn frame_time(&self) -> i64 {
        qpc_100ns() + self.lead_100ns()
    }

    /// Makes the list of windows behind the region the one that is registered.
    pub fn rebuild(&mut self) {
        let at = self.frame_time();
        let animator = &self.animator;
        let animating = |h: isize| animator.get(h).is_some();
        let include = self
            .options
            .window_filter
            .as_ref()
            .map(|f| &**f as &dyn Fn(isize) -> bool);
        let rules = Rules {
            animating: &animating,
            occlusion_cull: self.options.occlusion_cull,
            shadows: self.options.shadows,
            include,
            skip_process: self.skip_process,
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
                self.animator.get(h).is_none() && !list.iter().any(|e| e.hwnd == h) && is_iconic(h)
            })
            .collect();
        if !minimised.is_empty() {
            let now = qpc_100ns();
            let at = if now - self.event_at < 500_000 {
                self.event_at
            } else {
                now
            };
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
        if self
            .set
            .would_drop_leaving(&list, |h| self.animator.is_exiting(h))
        {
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
        *self
            .shared
            .last_list
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = list;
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
        s.busy_ns
            .fetch_add(started.elapsed().as_nanos() as u64, Ordering::Relaxed);
        s.busy_cycles
            .fetch_add(thread_cycles().saturating_sub(cycles), Ordering::Relaxed);
    }

    fn dispatch(&mut self, event: Event, started: Instant) {
        match event {
            Event::Command(code) => self.command(code, started),
            // Events may have been lost (the hub's hooks were off, or the queue overflowed): what was kept of the
            // windows may be stale, as after a `Resume`. A paused tracker keeps nothing, and its `Resume` lists.
            Event::Resync if !self.paused => {
                self.seed();
                self.rebuild();
            }
            Event::Resync => {}
            Event::Window { .. } if self.paused => {}
            Event::Window { kind, hwnd, at } => {
                // Ours never reach the list, so their events (a popup shown or hidden) rebuild nothing.
                if hwnd == self.mirror
                    || windows_set::is_left_out(
                        hwnd,
                        &self.own,
                        self.skip_process,
                        windows_set::window_process,
                    )
                {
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
                s.tick_ns
                    .fetch_add(started.elapsed().as_nanos() as u64, Ordering::Relaxed);
            }
            Some(Command::Region) => {
                let region = *self.shared.region.lock().unwrap_or_else(|p| p.into_inner());
                self.set.set_region(region);
                if !self.paused {
                    self.rebuild();
                }
                *self
                    .shared
                    .laid_out
                    .lock()
                    .unwrap_or_else(|p| p.into_inner()) = region;
                self.shared.acknowledge();
            }
            Some(Command::Pause) => {
                self.paused = true;
                self.dirty = false;
                self.animator.clear();
                self.end_burst();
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
    use super::super::win_events::Kind;
    use super::*;

    fn options(enabled: bool) -> MirrorOptions {
        let mut o = MirrorOptions::default();
        o.anim.enabled = enabled;
        o
    }

    fn tracker(own: Vec<isize>, region: Region) -> (ThumbTracker, Arc<TrackerShared>) {
        let shared = Arc::new(TrackerShared::new(region));
        // Mirror handle 1 is not in the z-order: every rebuild finds an empty list.
        (
            ThumbTracker::new(1, own, region, shared.clone(), options(true), 60),
            shared,
        )
    }

    #[test]
    fn pause_and_resume_are_acknowledged_without_a_mirror_window() {
        let region = Region {
            x: 0,
            y: 0,
            w: 100,
            h: 50,
        };
        let (mut tracker, shared) = tracker(vec![], region);
        tracker.handle(Event::Command(Command::Pause.code()));
        assert!(tracker.paused);
        // Window events are ignored while paused.
        tracker.handle(Event::Window {
            kind: Kind::Show,
            hwnd: 5,
            at: 0,
        });
        assert_eq!(shared.stats.rebuilds.load(Ordering::Relaxed), 1);
        tracker.handle(Event::Command(Command::Resume.code()));
        assert!(!tracker.paused);
        assert_eq!(shared.stats.rebuilds.load(Ordering::Relaxed), 2);
        assert!(shared.wait_ack(2, std::time::Duration::from_millis(5)));
    }

    #[test]
    fn a_resync_lists_the_windows_again_unless_the_tracker_is_paused() {
        let region = Region {
            x: 0,
            y: 0,
            w: 100,
            h: 50,
        };
        let (mut tracker, shared) = tracker(vec![], region);
        let rebuilds = || shared.stats.rebuilds.load(Ordering::Relaxed);
        let before = rebuilds();
        tracker.handle(Event::Resync);
        assert_eq!(rebuilds(), before + 1);
        tracker.handle(Event::Command(Command::Pause.code()));
        let paused = rebuilds();
        tracker.handle(Event::Resync);
        assert_eq!(
            rebuilds(),
            paused,
            "a paused tracker keeps nothing: its Resume lists"
        );
        assert!(tracker.paused);
    }

    #[test]
    fn a_region_command_takes_the_new_region_and_is_acknowledged() {
        let region = Region {
            x: 0,
            y: 0,
            w: 100,
            h: 50,
        };
        let (mut tracker, shared) = tracker(vec![], region);
        let moved = Region {
            x: 10,
            y: 20,
            w: 200,
            h: 60,
        };
        *shared.region.lock().unwrap() = moved;
        tracker.handle(Event::Command(Command::Region.code()));
        assert_eq!(tracker.set.region(), moved);
        assert_eq!(
            *shared.laid_out.lock().unwrap(),
            moved,
            "the capture tags its frames with the new region"
        );
        assert!(shared.wait_ack(1, std::time::Duration::from_millis(5)));
    }

    #[test]
    fn events_of_our_own_windows_change_nothing() {
        let region = Region {
            x: 0,
            y: 0,
            w: 100,
            h: 50,
        };
        let (mut tracker, shared) = tracker(vec![7], region);
        tracker.handle(Event::Window {
            kind: Kind::Show,
            hwnd: 7,
            at: 0,
        });
        tracker.handle(Event::Window {
            kind: Kind::Reorder,
            hwnd: 1,
            at: 0,
        });
        assert_eq!(shared.stats.rebuilds.load(Ordering::Relaxed), 1);
        // A structural event of another window rebuilds.
        tracker.handle(Event::Window {
            kind: Kind::Show,
            hwnd: 8,
            at: 0,
        });
        assert_eq!(shared.stats.rebuilds.load(Ordering::Relaxed), 2);
    }

    /// A tracker with an open animation of a window that does not exist and no clock thread (the test
    /// writes the clock's `tick_at` itself and plays the mirror's frames into the probe).
    fn animating() -> (ThumbTracker, Arc<TrackerShared>, Arc<ClockShared>) {
        use super::super::{anim::Animation, geometry::Rect};
        let (mut tracker, shared) = tracker(
            vec![],
            Region {
                x: 0,
                y: 0,
                w: 100,
                h: 50,
            },
        );
        let clock = tracker.clock_state.clone().expect("a clock state");
        tracker.clock = None;
        tracker.animator.start(Animation {
            hwnd: 5,
            kind: AnimKind::Open,
            t0: qpc_100ns() + 100_000_000,
            rect: Rect {
                left: 0,
                top: 0,
                right: 10,
                bottom: 10,
            },
            dpi_scale: 1.0,
            under: Vec::new(),
            from: None,
            visible: None,
            button: None,
        });
        (tracker, shared, clock)
    }

    /// One tick whose update lands in a mirror frame 5 ms later.
    fn tick_and_land(tracker: &mut ThumbTracker, shared: &TrackerShared, clock: &ClockShared) {
        clock.tick_at.store(qpc_100ns(), Ordering::SeqCst);
        tracker.on_tick();
        shared.probe.on_frame(qpc_100ns() + 50_000, 0);
    }

    #[test]
    fn the_landing_estimate_changes_at_the_end_of_a_burst_and_not_during_it() {
        let (mut tracker, shared, clock) = animating();
        let frame = settings::frame_ms(60);
        let lead = (1.5 * frame * 10_000.0).round() as i64;
        assert_eq!(tracker.lead_100ns(), lead);
        for i in 0..6 {
            tick_and_land(&mut tracker, &shared, &clock);
            assert_eq!(
                shared.stats.landing_estimate(),
                None,
                "tick {i}: still the same burst"
            );
            assert_eq!(tracker.estimate.current(), None);
        }
        assert_eq!(shared.stats.probe_arms.load(Ordering::Relaxed), 6);
        assert_eq!(
            shared.stats.landing_samples.load(Ordering::Relaxed),
            5,
            "the sixth is taken at the next tick"
        );
        // The window's animation is over now: this tick is the last of the burst.
        tracker.animator.retime(5, 0);
        clock.tick_at.store(qpc_100ns(), Ordering::SeqCst);
        tracker.on_tick();
        assert!(tracker.animator.is_empty());
        let est = shared
            .stats
            .landing_estimate()
            .expect("an estimate after the burst");
        assert_eq!(tracker.estimate.current(), Some(est));
        assert!((40_000..200_000).contains(&est), "about 5 ms: {est}");
        assert_eq!(shared.stats.landing_samples.load(Ordering::Relaxed), 6);
        assert_eq!(
            shared.stats.probe_arms.load(Ordering::Relaxed),
            6,
            "the last tick arms nothing"
        );
        assert!(!shared.probe.is_armed());
        // The product's lead is the fixed one: an estimate does not move it.
        assert_eq!(
            tracker.options.anim.lead,
            settings::Lead::Fixed {
                frames: settings::DEFAULT_LEAD_FRAMES
            }
        );
        assert_eq!(tracker.lead_100ns(), lead);
    }

    #[test]
    fn a_burst_with_no_mirror_frames_gives_no_estimate_and_the_trace_records_the_ticks() {
        let (mut tracker, shared, clock) = animating();
        shared.probe.set_trace(true);
        for _ in 0..4 {
            clock.tick_at.store(qpc_100ns(), Ordering::SeqCst);
            tracker.on_tick();
        }
        tracker.animator.retime(5, 0);
        clock.tick_at.store(qpc_100ns(), Ordering::SeqCst);
        tracker.on_tick();
        assert_eq!(shared.stats.landing_estimate(), None);
        assert!(!shared.probe.is_armed());
        let trace = shared.probe.drain_trace();
        assert_eq!(
            trace.len(),
            4,
            "the arms of ticks 1 to 4 were looked at by the ticks after them"
        );
        assert!(trace
            .iter()
            .all(|r| r.landing.is_none() && r.posted_at >= r.tick_at));
    }

    #[test]
    fn a_pause_ends_the_burst() {
        let (mut tracker, shared, clock) = animating();
        for _ in 0..5 {
            tick_and_land(&mut tracker, &shared, &clock);
        }
        assert_eq!(shared.stats.landing_estimate(), None);
        tracker.handle(Event::Command(Command::Pause.code()));
        assert!(
            shared.stats.landing_estimate().is_some(),
            "five samples fold in at the pause"
        );
        assert!(!shared.probe.is_armed());
    }

    #[test]
    fn a_window_that_is_gone_never_starts_an_animation() {
        let region = Region {
            x: 0,
            y: 0,
            w: 100,
            h: 50,
        };
        let (mut tracker, shared) = tracker(vec![], region);
        // The handle 9 does not exist: it is not drawn, so its first show is not an open.
        tracker.handle(Event::Window {
            kind: Kind::Show,
            hwnd: 9,
            at: qpc_100ns(),
        });
        tracker.handle(Event::Window {
            kind: Kind::Destroy,
            hwnd: 9,
            at: qpc_100ns(),
        });
        assert_eq!(shared.stats.opens.load(Ordering::Relaxed), 0);
        assert!(tracker.animator.is_empty());
    }
}

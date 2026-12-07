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
mod cull;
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
    UI::WindowsAndMessaging::{
        GetGUIThreadInfo, GetWindowThreadProcessId, IsIconic, GUITHREADINFO,
    },
};

pub use command::Command;
pub use stats::{TrackerShared, TrackerStats};

use super::{
    anim::{
        clock::{AnimClock, ClockShared},
        latency::{LatencyConfig, LatencyEstimate},
        settings, Animator, Kind as AnimKind,
    },
    fidelity::{hwnd, CullTrace},
    geometry::Region,
    options::MirrorOptions,
    thumbs::{Posing, ThumbSet},
    win_events::Event,
    windows_set::{self, frame_bounds, is_zoomed, Behind, WinEntry},
};
use crate::clock::{qpc_100ns, thread_cycles};

fn is_iconic(h: isize) -> bool {
    // SAFETY: a plain call with a handle by value; a stale handle gives false.
    unsafe { IsIconic(hwnd(h)) }.as_bool()
}

/// True when window `h` is in a move or size loop now: its thread's GUI state names it (`hwndMoveSize`). A window that
/// is gone, or a thread that cannot be asked, says no.
fn in_move_size_loop(h: isize) -> bool {
    // SAFETY: plain calls with a handle by value and a correctly sized out structure.
    unsafe {
        let thread = GetWindowThreadProcessId(hwnd(h), None);
        let mut info = GUITHREADINFO {
            cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        thread != 0 && GetGUIThreadInfo(thread, &mut info).is_ok() && info.hwndMoveSize == hwnd(h)
    }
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
    /// The windows that hide what the last list marked culled ([`windows_set::Behind::cull`]): a change of one of them
    /// makes a new list, see `cull.rs`.
    cull: CullTrace,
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
            cull: CullTrace::default(),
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
        // A move or size loop that is running goes on across a resync (its end is an event too), if the thread of the
        // window says so: only windows that are gone, or whose loop ended unseen, are forgotten.
        self.sizing
            .retain(|&h| all.contains(&h) && in_move_size_loop(h));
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
        self.rebuild_with(&mut |t| t.windows_behind());
    }

    /// [`rebuild`](Self::rebuild) with `find` making the list (a test makes its own).
    fn rebuild_with(&mut self, find: &mut dyn FnMut(&Self) -> Behind) {
        let at = self.frame_time();
        let found = find(self);
        // A placeholder is known only once registered. That list hid what such a cover hides; the next one does not
        // count it (it stays in `placeholders` while listed), so this cannot repeat for the same window. A list that
        // was held back registered nothing and its covers are not the new ones.
        if self.install(found, at) && self.cover_is_placeholder() {
            self.rebuild_with(find);
        }
    }

    /// Registers the list `found` (made for a frame that shows at `at`): the part of [`rebuild`](Self::rebuild) that
    /// does not read the OS. False when the list was held back (nothing registered).
    fn install(&mut self, found: Behind, at: i64) -> bool {
        let mut list = found.entries;
        self.hold_zoom_rects(&mut list);
        self.begin_minimises(&list);
        self.order = found.order;
        exit::merge_exiting(&mut list, self.animator.exiting());
        // A z-order change under a leaving window (closing the foreground window activates the
        // next one) makes the diff unregister it and register it again: DWM refuses a destroyed
        // window and the fade is gone. The list waits for the end of the exit animations (the
        // thumbnails keep their poses meanwhile; a window that opens or moves in that time shows
        // when they are over). What the cull no longer hides shows meanwhile, in its old slot.
        if self
            .set
            .would_drop_leaving(&list, |h| self.animator.is_exiting(h))
        {
            self.set.refresh(&list, &Posing::at(&self.animator, at));
            self.dirty = true;
            self.sync_clock();
            return false;
        }
        self.dirty = false;
        self.cull = found.cull;
        let registered = self.set.apply(&list, &Posing::at(&self.animator, at));
        let s = &self.shared.stats;
        s.rebuilds.fetch_add(1, Ordering::Relaxed);
        s.registered.fetch_add(registered as u64, Ordering::Relaxed);
        s.thumbs.store(self.set.len(), Ordering::Relaxed);
        // What the mirror shows: the windows the cull hides are registered, not listed.
        list.retain(|e| !e.culled);
        *self
            .shared
            .last_list
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = list;
        self.sync_clock();
        true
    }

    /// A window whose zoom state changed is announced by a location change that comes after the
    /// structural events (the reorder and the foreground change of the call): until it arrives
    /// the window keeps the rectangle it had, because DWM still shows it there (a maximise
    /// changes nothing visible for 95 ms) and the list would put its thumbnail at the new one a
    /// frame early.
    fn hold_zoom_rects(&self, list: &mut [WinEntry]) {
        if self.options.anim.active() && self.options.anim.kinds.morphs() {
            for e in list {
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
    }

    /// A minimise is announced after the window is already minimised (the first event is the
    /// reorder that sends it to the bottom of the z-order, ahead of `MINIMIZESTART`): a
    /// registered window that is minimised now and not in the list starts its animation here,
    /// with the order it had before (a minimised window is at the bottom of the new one).
    fn begin_minimises(&mut self, list: &[WinEntry]) {
        let minimised: Vec<isize> = self
            .set
            .windows()
            .filter(|&h| {
                self.animator.get(h).is_none()
                    && !self.set.is_culled(h)
                    && !list.iter().any(|e| e.hwnd == h)
                    && is_iconic(h)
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
                // Also releases a slow capture interval: a layout change is shown at once.
                self.shared.laid_out.set(region);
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
                // meanwhile must not count as new. A loop may have ended meanwhile, with no event seen.
                self.sizing.clear();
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
mod tests;

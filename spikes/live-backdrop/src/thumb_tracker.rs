//! The WinEvent handler that owns the thumbnails of the mirror (`mirror_thumbs::ThumbSet`) and plays
//! DWM's window animations on them (LB2b-3, `anim.rs`).
//!
//! It runs on the hook thread (`windows_set::WinEventWatcher`, asleep in `GetMessageW`):
//!
//! * a structural event rebuilds the window list (an `EnumWindows` and a diff);
//! * a location change of a window already in the set only lays its thumbnail out again;
//! * **the first show of a framed window** (a window never seen shown, in `seen`), **a hide** and **a
//!   destroy** of a window in the set start an animation (`begin`) when the settings allow it
//!   (`anim_settings`): the thumbnail of a window that opens is laid out scaled and faded from the first
//!   frame; the thumbnail of a window that leaves stays registered in its old slot of the z-order until the
//!   animation is over (`merge_exiting`). A rebuild that would register such a thumbnail again (a
//!   z-order change under it: closing the foreground window activates the next one) is held back until
//!   the last exit animation is over (`dirty`): DWM refuses a destroyed window. An app cloak
//!   (`DWM_CLOAKED_APP`) is not an exit yet: DWM's behaviour for it is not measured (README, "LB2b-3 results");
//! * while an animation runs, the clock thread (`anim_clock.rs`) posts `CMD_TICK` once per compositor frame
//!   (at most the glass's frame cap), and `on_tick` lays the animated thumbnails out for the time the next
//!   frame shows. The clock is parked when the last animation ends: nothing runs between events.

use std::{
    collections::{HashMap, HashSet},
    sync::{
        atomic::{AtomicU64, AtomicUsize, Ordering},
        Arc, Condvar, Mutex,
    },
    time::Instant,
};

use windows::Win32::{
    System::Threading::GetCurrentThreadId,
    UI::WindowsAndMessaging::{IsIconic, IsZoomed},
};

use crate::{
    anim::{Animation, Animator, Kind as AnimKind},
    anim_clock::{AnimClock, ClockShared},
    anim_curves::curves_for,
    anim_settings,
    layout::Region,
    mirror_thumbs::{Posing, ThumbSet},
    shadow_margin::{reach, window_dpi, Margin},
    sys::{cpu::current_thread_cycles, win::qpc_100ns},
    window_detail::animates,
    windows_set::{self, behind, hwnd, Event, Kind, Rect, WinEntry},
};

/// The height of the Windows taskbar at 96 DPI: where a minimising window goes when the shell gave no
/// answer (the measured anchor of the primary monitor is its top edge).
const TASKBAR_HEIGHT_96: f32 = 48.0;

/// Where a window with no answer from the shell shrinks to when it minimises: the top edge of the
/// taskbar at the middle of the monitor that holds `rect` (the measured anchor on the test machine was
/// the top edge of the taskbar, at the x of the window's button, which is not known without the shell).
pub fn fallback_button(rect: Rect, dpi_scale: f32) -> (f32, f32) {
    let (cx, cy) = ((rect.left + rect.right) / 2, (rect.top + rect.bottom) / 2);
    match crate::sys::win::monitor_at(cx, cy) {
        Some(m) => (
            m.x as f32 + m.w as f32 / 2.0,
            (m.y + m.h as i32) as f32 - TASKBAR_HEIGHT_96 * dpi_scale,
        ),
        None => (cx as f32, rect.bottom as f32),
    }
}

/// The rectangle a window flying between `rect` and the point `p` ranges over.
fn flight(rect: Rect, p: (f32, f32)) -> Rect {
    rect.union(&Rect {
        left: p.0.floor() as i32,
        top: p.1.floor() as i32,
        right: p.0.ceil() as i32 + 1,
        bottom: p.1.ceil() as i32 + 1,
    })
}

/// Counters the tracker keeps, printed when the source stops.
#[derive(Debug, Default)]
pub struct TrackerStats {
    pub rebuilds: AtomicU64,
    pub registered: AtomicU64,
    pub moves: AtomicU64,
    pub ignored_moves: AtomicU64,
    /// Nanoseconds spent in the handler (rebuilds and moves), thread CPU is in the idle test.
    pub busy_ns: AtomicU64,
    /// TSC cycles the tracker thread used inside the handler (`cpu::Calibration` turns them into ms):
    /// the CPU of the tracker, which `busy_ns` (wall time, DWM calls included) overstates.
    pub busy_cycles: AtomicU64,
    /// Animations started (LB2b-3), by kind.
    pub opens: AtomicU64,
    pub hides: AtomicU64,
    pub closes: AtomicU64,
    /// LB2b-4: minimises, restores (from minimised), maximises and restore-downs started.
    pub minimizes: AtomicU64,
    pub restores: AtomicU64,
    pub maximizes: AtomicU64,
    pub restore_downs: AtomicU64,
    /// Clock ticks the tracker handled, and the nanoseconds it spent in them (the pose updates).
    pub ticks: AtomicU64,
    pub tick_ns: AtomicU64,
    /// Thumbnails registered now (after each change): the leak check of the animation test.
    pub thumbs: AtomicUsize,
}

/// Commands posted to the tracker's thread.
pub const CMD_REBUILD: usize = 1;
pub const CMD_REGION: usize = 2;
/// Option B (LB4): drop every thumbnail and ignore window events until `CMD_RESUME`. Acknowledged
/// through [`TrackerShared::ack`].
pub const CMD_PAUSE: usize = 3;
/// Leave option B: register the thumbnails again. Acknowledged through [`TrackerShared::ack`].
pub const CMD_RESUME: usize = 4;
/// The animation clock ticked (`anim_clock.rs`).
pub const CMD_TICK: usize = 5;

/// What the tracker shares with the source on the UI thread.
pub struct TrackerShared {
    pub region: Mutex<Region>,
    pub stats: TrackerStats,
    /// The window list of the last rebuild, for the log.
    pub last_list: Mutex<Vec<WinEntry>>,
    /// Count of `CMD_PAUSE` / `CMD_RESUME` commands the tracker has finished.
    pub ack: (Mutex<u64>, Condvar),
    /// The animation clock's counters (set when the tracker thread has made the clock).
    pub clock: Mutex<Option<Arc<ClockShared>>>,
    /// The taskbar button minimises and restores scale about, when something knows it (LB2b-4: nothing
    /// in the product yet; the acceptance test measures it from a minimise and puts it here). `None`:
    /// [`fallback_button`].
    pub button: Mutex<Option<(f32, f32)>>,
}

impl std::fmt::Debug for TrackerShared {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TrackerShared").field("stats", &self.stats).finish_non_exhaustive()
    }
}

impl TrackerShared {
    pub fn new(region: Region) -> Self {
        Self {
            region: Mutex::new(region),
            stats: TrackerStats::default(),
            last_list: Mutex::new(Vec::new()),
            ack: (Mutex::new(0), Condvar::new()),
            clock: Mutex::new(None),
            button: Mutex::new(None),
        }
    }

    /// Waits until `count` pause / resume commands are done (at most `timeout`).
    pub fn wait_ack(&self, count: u64, timeout: std::time::Duration) -> bool {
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

/// How the animator is driven.
#[derive(Clone, Copy, Debug)]
pub struct AnimConfig {
    /// At most this many ticks per second (the glass's frame cap); 0: every compositor frame.
    pub fps_cap: u32,
    /// One compositor frame, in milliseconds.
    pub frame_ms: f64,
    /// How far ahead of the tick the poses are evaluated, in compositor frames: an update made at a
    /// tick reaches the screen in a later frame.
    pub lead_frames: f64,
}

/// The common lead of the poses, in compositor frames: the poses are evaluated this long after the
/// compositor's tick, plus the trim of each kind (`anim::Kind::lead_trim_frames`). Calibrated with
/// `--test anim --anim-events open,hide,close` (280 Hz uncapped, then the 60 fps cap on a 240 Hz
/// monitor), README "LB2b-3 results".
pub const DEFAULT_LEAD_FRAMES: f64 = 1.5;

impl AnimConfig {
    pub fn new(fps_cap: u32, refresh_hz: u32) -> Self {
        Self {
            fps_cap,
            frame_ms: 1000.0 / f64::from(refresh_hz.max(1)),
            lead_frames: DEFAULT_LEAD_FRAMES,
        }
    }

    /// The lead in 100 ns units.
    fn lead_100ns(&self) -> i64 {
        (self.lead_frames * self.frame_ms * 10_000.0).round() as i64
    }
}

/// Puts every animation that is leaving back into `list` (bottom to top), directly above the first
/// window of its `under` that is in the list, at the bottom when none is: a window that is hidden or
/// destroyed is not in the list any more, but DWM draws its fade over what is below it, in its old
/// slot of the z-order. A window that is in the list already stays where it is.
pub fn merge_exiting<'a>(list: &mut Vec<WinEntry>, exiting: impl IntoIterator<Item = &'a Animation>) {
    for a in exiting {
        if list.iter().any(|e| e.hwnd == a.hwnd) {
            continue;
        }
        let at = a
            .under
            .iter()
            .find_map(|u| list.iter().position(|e| e.hwnd == *u))
            .map_or(0, |i| i + 1);
        list.insert(
            at,
            WinEntry {
                hwnd: a.hwnd,
                rect: a.rect,
            },
        );
    }
}

/// The windows below `h` in `order` (bottom to top), nearest first.
pub fn under_of(order: &[isize], h: isize) -> Vec<isize> {
    match order.iter().position(|&w| w == h) {
        Some(i) => order[..i].iter().rev().copied().collect(),
        None => Vec::new(),
    }
}

/// A rebuild that was held back (`ThumbTracker::dirty`) is made when the last exit animation is over.
pub fn deferred_rebuild_due(dirty: bool, exiting: usize) -> bool {
    dirty && exiting == 0
}

/// The WinEvent handler: owns the thumbnails.
pub struct ThumbTracker {
    set: ThumbSet,
    mirror: isize,
    own: Vec<isize>,
    shared: Arc<TrackerShared>,
    /// Option B: no thumbnails, events ignored.
    paused: bool,
    animator: Animator,
    /// Windows that have been shown (or existed when the tracker started): the first show of a window
    /// not in it is an "open"; a window that is shown again after a hide is not animated by DWM.
    /// Forgotten on `Destroy`, so a reused window handle is new again.
    seen: HashSet<isize>,
    /// Every window below the mirror at the last rebuild, bottom to top (what an exit animation goes
    /// above).
    order: Vec<isize>,
    /// The last window rectangle seen of every top-level window that is not minimised (the rectangle a
    /// minimise starts from, and the one a maximise or a restore-down comes from: by the time the event
    /// reaches the hook the window is already in its new place).
    rects: HashMap<isize, Rect>,
    /// The visible frame (`DWMWA_EXTENDED_FRAME_BOUNDS`) at the same moment as `rects`: the maximise and
    /// restore-down morphs run on it.
    visibles: HashMap<isize, Rect>,
    /// Windows that are maximised (`IsZoomed`): a change of that, outside a move or size loop, is a
    /// maximise or a restore-down.
    zoomed: HashSet<isize>,
    /// Windows in a move or size loop (a window dragged off its maximised state is not animated).
    sizing: HashSet<isize>,
    /// When the hook callback of the window event being handled was entered (`win::qpc_100ns`), 0 before
    /// the first: the time a minimise found by a rebuild counts from.
    event_at: i64,
    /// A rebuild was held back because it would have registered the thumbnail of a leaving window again
    /// (see `rebuild`): made when the last exit animation is over.
    dirty: bool,
    clock: Option<AnimClock>,
    clock_state: Option<Arc<ClockShared>>,
    config: AnimConfig,
}

impl ThumbTracker {
    /// Must be called on the thread that will handle the events (the clock posts its ticks to it).
    pub fn new(
        mirror: isize,
        own: Vec<isize>,
        region: Region,
        shared: Arc<TrackerShared>,
        config: AnimConfig,
    ) -> Self {
        anim_settings::refresh();
        // The animation ticks arrive here as messages and each one is a frame of animation: the thread
        // must run as soon as the clock posts it, also while the machine is busy. It sleeps in
        // `GetMessageW` between events, so the priority costs nothing.
        let _ = unsafe {
            windows::Win32::System::Threading::SetThreadPriority(
                windows::Win32::System::Threading::GetCurrentThread(),
                windows::Win32::System::Threading::THREAD_PRIORITY_HIGHEST,
            )
        };
        let clock = AnimClock::start(
            unsafe { GetCurrentThreadId() },
            CMD_TICK,
            config.fps_cap,
            config.frame_ms,
        );
        let clock = match clock {
            Ok(c) => Some(c),
            Err(e) => {
                println!("animation clock not started, no window animations: {e}");
                None
            }
        };
        let clock_state = clock.as_ref().map(AnimClock::shared);
        *shared.clock.lock().unwrap_or_else(|p| p.into_inner()) = clock_state.clone();
        let mut t = Self {
            set: ThumbSet::new(mirror, region),
            mirror,
            own,
            shared,
            paused: false,
            animator: Animator::new(config.frame_ms),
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
            config,
        };
        t.seed();
        t.rebuild();
        t
    }

    /// What is known of the windows that exist now: they have been shown, where they are, which are
    /// maximised.
    fn seed(&mut self) {
        let all = windows_set::top_level_windows();
        self.seen = all.iter().copied().collect();
        self.rects.clear();
        self.visibles.clear();
        self.zoomed.clear();
        self.sizing.clear();
        for h in all {
            if !unsafe { IsIconic(hwnd(h)) }.as_bool() {
                if let Some(r) = windows_set::window_rect(h) {
                    self.rects.insert(h, r);
                    self.visibles.insert(h, crate::window_detail::frame_bounds(h).unwrap_or(r));
                }
            }
            if unsafe { IsZoomed(hwnd(h)) }.as_bool() {
                self.zoomed.insert(h);
            }
        }
    }

    fn region(&self) -> Region {
        self.set.region()
    }

    /// The time the next change shows: now plus the lead.
    fn frame_time(&self) -> i64 {
        qpc_100ns() + self.config.lead_100ns()
    }

    pub fn rebuild(&mut self) {
        let at = self.frame_time();
        let animator = &self.animator;
        let found = behind(self.mirror, self.region(), &self.own, &|h| {
            animator.get(h).is_some()
        });
        let mut list = found.entries;
        // A window whose zoom state changed is announced by a location change that comes after the
        // structural events (the reorder and the foreground change of the call): until it arrives the
        // window keeps the rectangle it had, because DWM still shows it there (a maximise changes nothing
        // visible for 95 ms) and the list would put its thumbnail at the new one a frame early.
        if anim_settings::enabled() {
            for e in &mut list {
                let zoomed = unsafe { IsZoomed(hwnd(e.hwnd)) }.as_bool();
                if zoomed != self.zoomed.contains(&e.hwnd)
                    && !self.sizing.contains(&e.hwnd)
                    && self.animator.get(e.hwnd).is_none()
                {
                    if let Some(&old) = self.rects.get(&e.hwnd) {
                        e.rect = old;
                    }
                }
            }
        }
        // A minimise is announced after the window is already minimised (the first event is the reorder
        // that sends it to the bottom of the z-order, ahead of `MINIMIZESTART`): a registered window that
        // is minimised now and not in the list starts its animation here, with the order it had before
        // (a minimised window is at the bottom of the new one).
        let minimised: Vec<isize> = self
            .set
            .windows()
            .filter(|&h| {
                self.animator.get(h).is_none()
                    && !list.iter().any(|e| e.hwnd == h)
                    && unsafe { IsIconic(hwnd(h)) }.as_bool()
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
        merge_exiting(&mut list, self.animator.exiting());
        // A z-order change under a leaving window (closing the foreground window activates the next one)
        // makes the diff unregister it and register it again: DWM refuses a destroyed window and the fade
        // is gone. The list waits for the end of the exit animations (the thumbnails keep their poses
        // meanwhile; a window that opens or moves in that time shows when they are over).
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

    pub fn handle(&mut self, event: Event) {
        let started = Instant::now();
        let cycles = current_thread_cycles();
        self.dispatch(event, started);
        let s = &self.shared.stats;
        s.busy_ns
            .fetch_add(started.elapsed().as_nanos() as u64, Ordering::Relaxed);
        s.busy_cycles.fetch_add(
            current_thread_cycles().saturating_sub(cycles),
            Ordering::Relaxed,
        );
    }

    fn dispatch(&mut self, event: Event, started: Instant) {
        match event {
            Event::Command(CMD_REBUILD) if !self.paused => self.rebuild(),
            Event::Command(CMD_TICK) => {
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
            Event::Command(CMD_REGION) => {
                let region = *self.shared.region.lock().unwrap_or_else(|p| p.into_inner());
                self.set.set_region(region);
                if !self.paused {
                    self.rebuild();
                }
            }
            Event::Command(CMD_PAUSE) => {
                self.paused = true;
                self.dirty = false;
                self.animator.clear();
                self.set.clear();
                self.shared.stats.thumbs.store(0, Ordering::Relaxed);
                self.sync_clock();
                self.shared.acknowledge();
            }
            Event::Command(CMD_RESUME) => {
                self.paused = false;
                // Events were not looked at while paused: the handle of a window that was destroyed
                // meanwhile must not stay in `seen` (it may be reused), and one created meanwhile must
                // not count as new.
                self.seed();
                self.rebuild();
                self.shared.acknowledge();
            }
            Event::Command(_) => {}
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

    /// `at`: when the hook callback was entered (`win::qpc_100ns`), the time an animation counts from.
    fn on_window(&mut self, kind: Kind, h: isize, at: i64) {
        match kind {
            Kind::Destroy => self.on_destroy(h, at),
            Kind::Show | Kind::Uncloaked => self.on_show(kind, h, at),
            Kind::Hide => self.on_hide(h, at),
            Kind::MinimizeStart => self.on_minimize_start(h, at),
            Kind::MinimizeEnd => self.on_minimize_end(h, at),
            _ => {
                // A window that was hidden for having no content may have some now.
                self.set.recheck(h);
                match kind {
                    Kind::MoveSizeStart => {
                        self.sizing.insert(h);
                    }
                    Kind::MoveSizeEnd => {
                        self.sizing.remove(&h);
                    }
                    _ => {}
                }
                if kind.is_structural() {
                    self.rebuild();
                } else if kind == Kind::Location {
                    self.on_location(h, at);
                }
            }
        }
    }

    /// `EVENT_SYSTEM_MINIMIZESTART`: the window shrinks into its taskbar button (DWM keeps drawing its
    /// thumbnail); it is no longer in the window list, so the animation holds its slot.
    fn on_minimize_start(&mut self, h: isize, at: i64) {
        self.set.recheck(h);
        if self.animator.get(h).is_some_and(|a| a.kind == AnimKind::Minimize) {
            // Found by the rebuild of the reorder that came first: this event is the time the curves
            // were measured from.
            let hook_ms = f64::from(curves_for(AnimKind::Minimize.event()).call_to_hook_ms);
            self.animator.retime(h, at - (hook_ms * 10_000.0) as i64);
        } else if !self.animator.is_exiting(h) {
            self.begin(AnimKind::Minimize, h, at);
        }
        self.rebuild();
    }

    /// `EVENT_SYSTEM_MINIMIZEEND`: the window grows back from the button. DWM draws it from its first
    /// frame, so it behaves like an arriving window (the list has it again).
    fn on_minimize_end(&mut self, h: isize, at: i64) {
        // Restored while it was still shrinking: no animation measured for that.
        self.animator.cancel(h);
        if let Some(r) = windows_set::window_rect(h) {
            self.rects.insert(h, r);
            self.visibles.insert(h, crate::window_detail::frame_bounds(h).unwrap_or(r));
        }
        self.begin(AnimKind::Restore, h, at);
        self.rebuild();
    }

    /// `Destroy` is delivered for every window object that goes (child windows too, and for windows
    /// that no longer exist: `GetAncestor` could not tell): only a window of the set matters.
    fn on_destroy(&mut self, h: isize, at: i64) {
        self.seen.remove(&h);
        self.rects.remove(&h);
        self.visibles.remove(&h);
        self.zoomed.remove(&h);
        self.sizing.remove(&h);
        if !self.set.contains(h) {
            return;
        }
        // A window that is minimising or being destroyed while minimised has no close animation.
        if self.animator.get(h).is_some_and(|a| a.kind == AnimKind::Minimize) {
            self.animator.cancel(h);
            self.rebuild();
            return;
        }
        // `DestroyWindow` of a visible window hides it first: the `Hide` event came before and started an
        // animation, which is the close.
        if self.animator.is_exiting(h) {
            // Nothing changed for the list since the hide: no rebuild. The animation counts as a close.
            if self.animator.retarget(h, AnimKind::Close) {
                let s = &self.shared.stats;
                let _ = s.hides.try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_sub(1));
                s.closes.fetch_add(1, Ordering::Relaxed);
            }
            return;
        }
        self.begin(AnimKind::Close, h, at);
        self.rebuild();
    }

    fn on_hide(&mut self, h: isize, at: i64) {
        self.set.recheck(h);
        if self.set.contains(h) && !self.animator.is_exiting(h) {
            self.begin(AnimKind::Hide, h, at);
        }
        self.rebuild();
    }

    /// A window was shown or uncloaked. Only the first show of a window DWM draws is an "open": a window
    /// shown again after a hide has no animation, and a window that starts cloaked or comes back from a
    /// shell cloak (another desktop) has none that was measured.
    fn on_show(&mut self, kind: Kind, h: isize, at: i64) {
        self.set.recheck(h);
        let drawn = windows_set::skip_reason(h).is_none();
        if let Some(r) = windows_set::window_rect(h).filter(|_| drawn) {
            self.rects.insert(h, r);
            self.visibles.insert(h, crate::window_detail::frame_bounds(h).unwrap_or(r));
            // A window that shows already maximised does not morph.
            if unsafe { IsZoomed(hwnd(h)) }.as_bool() {
                self.zoomed.insert(h);
            } else {
                self.zoomed.remove(&h);
            }
        }
        if self.animator.is_exiting(h) {
            // Shown again while it was leaving: DWM does not animate that either.
            self.animator.cancel(h);
        } else if drawn && self.seen.insert(h) && kind == Kind::Show {
            self.begin(AnimKind::Open, h, at);
        } else if drawn {
            self.seen.insert(h);
        }
        self.rebuild();
    }

    /// Starts the animation of `kind` for `h`, if the settings allow it, DWM animates this kind of
    /// window and it reaches the region. `at`: when the hook callback of the event was entered. Returns
    /// whether one started.
    fn begin(&mut self, kind: AnimKind, h: isize, at: i64) -> bool {
        if !anim_settings::enabled() || self.clock.is_none() {
            return false;
        }
        let mut button = None;
        let (rect, dpi_scale) = match kind {
            AnimKind::Open => {
                let Some(rect) = windows_set::window_rect(h) else {
                    return false;
                };
                if !animates(h) || !self.reaches(h, rect) {
                    return false;
                }
                (rect, window_dpi(h) as f32 / 96.0)
            }
            // A window that leaves is already in the set (so it reaches the region), and the window
            // itself may be gone: what the thumbnail remembers is what there is.
            AnimKind::Hide | AnimKind::Close => match self.set.info(h) {
                Some(info) if info.animated => (info.rect, info.dpi_scale),
                _ => return false,
            },
            // A window that minimises may not be in the set (its list entry went with the first location
            // change of the minimise, or it never touched the region before the flight): the rectangle
            // it had is the last one seen. The flight to the button may cross the region.
            AnimKind::Minimize => {
                let (rect, dpi_scale, animated) = match self.set.info(h) {
                    Some(i) => (i.rect, i.dpi_scale, i.animated),
                    None => match self.rects.get(&h) {
                        Some(&r) => (r, window_dpi(h) as f32 / 96.0, animates(h)),
                        None => return false,
                    },
                };
                if !animated {
                    return false;
                }
                let b = self.button_for(rect, dpi_scale);
                if !self.reaches(h, flight(rect, b)) {
                    return false;
                }
                button = Some(b);
                (rect, dpi_scale)
            }
            AnimKind::Restore => {
                let Some(rect) = windows_set::window_rect(h) else {
                    return false;
                };
                if !animates(h) {
                    return false;
                }
                let dpi_scale = window_dpi(h) as f32 / 96.0;
                let b = self.button_for(rect, dpi_scale);
                if !self.reaches(h, flight(rect, b)) {
                    return false;
                }
                button = Some(b);
                (rect, dpi_scale)
            }
            // `begin_morph` calls `launch` itself (it knows the old rectangle).
            AnimKind::Maximize | AnimKind::RestoreDown => return false,
        };
        self.launch(kind, h, at, rect, dpi_scale, None, None, button);
        true
    }

    /// Maximise or restore-down of `h`: `old` is its visible frame before (its rectangle when that is not
    /// known), `new` the window rectangle it has now and `visible` the visible frame in it.
    fn begin_morph(
        &mut self,
        kind: AnimKind,
        h: isize,
        old: Option<Rect>,
        new: Rect,
        visible: Rect,
        at: i64,
    ) -> bool {
        if !anim_settings::enabled() || self.clock.is_none() {
            return false;
        }
        let Some(old) = old else {
            return false;
        };
        if old == visible || !animates(h) || !self.reaches(h, old.union(&new)) {
            return false;
        }
        self.launch(kind, h, at, new, window_dpi(h) as f32 / 96.0, Some(old), Some(visible), None);
        true
    }

    /// Whether a window whose rectangle ranges over `r` (animating) touches the region; a window that
    /// does not costs a clock for nothing. The animated rectangle stays within a few px of `r`.
    fn reaches(&self, h: isize, r: Rect) -> bool {
        let slack = Margin { left: 16, top: 16, right: 16, bottom: 16 };
        slack
            .grow(reach(h, r))
            .intersect(&Rect::of_region(self.region()))
            .is_some()
    }

    /// The point a minimise or restore scales about: `TrackerShared::button` when something knows the
    /// window's taskbar button (the acceptance test measures it), else the middle of the taskbar's top
    /// edge ([`fallback_button`]).
    fn button_for(&self, rect: Rect, dpi_scale: f32) -> (f32, f32) {
        let known = *self.shared.button.lock().unwrap_or_else(|p| p.into_inner());
        known.unwrap_or_else(|| fallback_button(rect, if dpi_scale > 0.0 { dpi_scale } else { 1.0 }))
    }

    /// Starts the animation (the checks are done).
    #[allow(clippy::too_many_arguments)]
    fn launch(
        &mut self,
        kind: AnimKind,
        h: isize,
        at: i64,
        rect: Rect,
        dpi_scale: f32,
        from: Option<Rect>,
        visible: Option<Rect>,
        button: Option<(f32, f32)>,
    ) {
        let curves = curves_for(kind.event());
        let t0 = at - (f64::from(curves.call_to_hook_ms) * 10_000.0) as i64;
        let under = if kind.is_exit() {
            under_of(&self.order, h)
        } else {
            Vec::new()
        };
        self.animator.start(Animation {
            hwnd: h,
            kind,
            t0,
            rect,
            dpi_scale: if dpi_scale > 0.0 { dpi_scale } else { 1.0 },
            under,
            from,
            visible,
            button,
        });
        let s = &self.shared.stats;
        let counter = match kind {
            AnimKind::Open => &s.opens,
            AnimKind::Hide => &s.hides,
            AnimKind::Close => &s.closes,
            AnimKind::Minimize => &s.minimizes,
            AnimKind::Restore => &s.restores,
            AnimKind::Maximize => &s.maximizes,
            AnimKind::RestoreDown => &s.restore_downs,
        };
        counter.fetch_add(1, Ordering::Relaxed);
    }

    /// A compositor frame (at most the cap): lays the animated thumbnails out for the time the next
    /// frame shows, ends the animations that are over.
    fn on_tick(&mut self) {
        if self.animator.is_empty() {
            self.sync_clock();
            return;
        }
        // The time of the compositor frame the clock woke for, not of this handler (a thread hop later, by a
        // varying amount), plus the lead.
        let tick = self
            .clock_state
            .as_ref()
            .map_or(0, |c| c.tick_at.load(Ordering::SeqCst));
        let at = if tick > 0 {
            tick + self.config.lead_100ns()
        } else {
            self.frame_time()
        };
        let over = self.animator.expire(at);
        // A window that left is gone first (a last full-opacity pose for it would show for a frame).
        let mut rebuild = false;
        // Only looked up (a monitor query) when an animation ends: most ticks end none.
        let mut looked_up = None;
        for a in &over {
            if a.kind.is_exit() {
                self.set.remove(a.hwnd);
            } else {
                let visible = *looked_up.get_or_insert_with(|| windows_set::visible_region(self.set.region()));
                if a.rect.intersect(&visible) == Some(visible) {
                    // A window that covers the region may now hide what is under it: the occlusion cull
                    // (held off while it faded in) applies again. Any other window changes nothing.
                    rebuild = true;
                }
            }
        }
        // The rebuild held back while a window was leaving: due when the last one is gone.
        if deferred_rebuild_due(self.dirty, self.animator.exiting().count()) {
            rebuild = true;
        }
        self.set.update_poses(&Posing::at(&self.animator, at));
        self.shared
            .stats
            .thumbs
            .store(self.set.len(), Ordering::Relaxed);
        if rebuild {
            self.rebuild();
        } else {
            self.sync_clock();
        }
    }

    fn on_location(&mut self, h: isize, at: i64) {
        let Some(rect) = windows_set::window_rect(h) else {
            return;
        };
        // A minimised window is parked far off screen: its rectangle is not one to remember.
        if !unsafe { IsIconic(hwnd(h)) }.as_bool() {
            let old = self.rects.insert(h, rect);
            let visible = crate::window_detail::frame_bounds(h).unwrap_or(rect);
            let old_visible = self.visibles.insert(h, visible);
            let zoomed = unsafe { IsZoomed(hwnd(h)) }.as_bool();
            if zoomed != self.zoomed.contains(&h) {
                if zoomed {
                    self.zoomed.insert(h);
                } else {
                    self.zoomed.remove(&h);
                }
                // A window dragged off its maximised state (or snapped by hand) is not morphed by DWM.
                let kind = if zoomed { AnimKind::Maximize } else { AnimKind::RestoreDown };
                if !self.sizing.contains(&h) && !self.animator.is_exiting(h) && self.begin_morph(kind, h, old_visible.or(old), rect, visible, at) {
                    // The thumbnail is laid out with the first pose now, not at the next tick (it
                    // would show once at the new rectangle), and a window that did not reach the region
                    // before joins the list.
                    self.rebuild();
                    return;
                }
            }
        }
        let clip = Rect::of_region(self.region());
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

impl Drop for ThumbTracker {
    fn drop(&mut self) {
        // The clock first: it must not post to a thread that is about to end.
        self.clock = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(l: i32, t: i32, r: i32, b: i32) -> Rect {
        Rect { left: l, top: t, right: r, bottom: b }
    }

    fn entry(hwnd: isize) -> WinEntry {
        WinEntry { hwnd, rect: rect(0, 0, 10, 10) }
    }

    fn leaving(hwnd: isize, under: &[isize]) -> Animation {
        Animation {
            hwnd,
            kind: AnimKind::Close,
            t0: 0,
            rect: rect(5, 5, 50, 50),
            dpi_scale: 1.0,
            under: under.to_vec(),
            from: None,
            visible: None,
            button: None,
        }
    }

    fn hwnds(list: &[WinEntry]) -> Vec<isize> {
        list.iter().map(|e| e.hwnd).collect()
    }

    #[test]
    fn a_leaving_window_goes_back_above_the_window_that_was_below_it() {
        let mut list = vec![entry(1), entry(2), entry(4)];
        // 3 was between 2 and 4: it goes back there, with the rectangle it had.
        merge_exiting(&mut list, [&leaving(3, &[2, 1])]);
        assert_eq!(hwnds(&list), vec![1, 2, 3, 4]);
        assert_eq!(list[2].rect, rect(5, 5, 50, 50));
    }

    #[test]
    fn a_leaving_window_whose_neighbour_is_gone_uses_the_next_one_down_or_the_bottom() {
        // The window below it (9) is not in the list (culled, or gone too): the next one down is.
        let mut list = vec![entry(1), entry(2)];
        merge_exiting(&mut list, [&leaving(3, &[9, 2, 1])]);
        assert_eq!(hwnds(&list), vec![1, 2, 3]);
        // None of them is: the bottom.
        let mut list = vec![entry(1), entry(2)];
        merge_exiting(&mut list, [&leaving(3, &[9, 8])]);
        assert_eq!(hwnds(&list), vec![3, 1, 2]);
        // Nothing known below it: the bottom too.
        let mut list = vec![entry(1)];
        merge_exiting(&mut list, [&leaving(3, &[])]);
        assert_eq!(hwnds(&list), vec![3, 1]);
    }

    #[test]
    fn a_window_that_is_in_the_list_stays_where_it_is_and_several_leave_together() {
        let mut list = vec![entry(1), entry(3), entry(4)];
        merge_exiting(&mut list, [&leaving(3, &[1])]);
        assert_eq!(hwnds(&list), vec![1, 3, 4]);
        // Two leaving windows over the same neighbour end up above it, the later one nearer to it.
        let mut list = vec![entry(1), entry(5)];
        merge_exiting(&mut list, [&leaving(2, &[1]), &leaving(3, &[1])]);
        assert_eq!(hwnds(&list), vec![1, 3, 2, 5]);
        // A closed cover window: what was under it is in the list again, the window goes over it.
        let mut list = vec![entry(1), entry(2)];
        merge_exiting(&mut list, [&leaving(8, &[2, 1])]);
        assert_eq!(hwnds(&list), vec![1, 2, 8]);
    }

    #[test]
    fn the_windows_under_a_window_are_listed_nearest_first() {
        let order = [10, 20, 30, 40];
        assert_eq!(under_of(&order, 30), vec![20, 10]);
        assert_eq!(under_of(&order, 10), Vec::<isize>::new());
        assert!(under_of(&order, 99).is_empty());
    }

    #[test]
    fn a_held_back_rebuild_is_made_when_the_last_exit_animation_is_over() {
        // Nothing was held back: nothing to do, whatever is leaving.
        assert!(!deferred_rebuild_due(false, 0));
        assert!(!deferred_rebuild_due(false, 2));
        // Held back: not while a window still leaves, then at once.
        assert!(!deferred_rebuild_due(true, 1));
        assert!(!deferred_rebuild_due(true, 3));
        assert!(deferred_rebuild_due(true, 0));
    }

    #[test]
    fn a_flight_to_a_point_ranges_over_the_window_and_the_point() {
        let r = rect(100, 100, 400, 300);
        assert_eq!(flight(r, (250.4, 200.0)), r);
        let f = flight(r, (-1126.2, 1391.7));
        assert_eq!((f.left, f.top, f.right, f.bottom), (-1127, 100, 400, 1393));
    }

    #[test]
    fn the_fallback_button_is_the_top_edge_of_the_taskbar_of_the_window_s_monitor() {
        // The window is on a monitor of this desktop (or the nearest one): the point is on it, at its
        // bottom edge less the taskbar (48 px at 96 DPI, scaled by the window's DPI).
        let p = fallback_button(rect(100, 100, 400, 300), 1.0);
        let m = crate::sys::win::monitor_at(250, 200).expect("a monitor");
        assert_eq!(p, (m.x as f32 + m.w as f32 / 2.0, (m.y + m.h as i32) as f32 - 48.0));
        let big = fallback_button(rect(100, 100, 400, 300), 2.0);
        assert_eq!(big.1, (m.y + m.h as i32) as f32 - 96.0);
    }

    #[test]
    fn the_lead_is_in_compositor_frames() {
        let cfg = AnimConfig { fps_cap: 0, frame_ms: 1000.0 / 280.0, lead_frames: 1.0 };
        assert_eq!(cfg.lead_100ns(), 35_714);
        let cfg = AnimConfig::new(60, 144);
        assert!((cfg.frame_ms - 6.944).abs() < 1e-3);
        assert_eq!(cfg.fps_cap, 60);
        // A display that reports no refresh rate is not a division by zero.
        assert!(AnimConfig::new(0, 0).frame_ms.is_finite());
    }
}

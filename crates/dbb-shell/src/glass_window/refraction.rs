//! Refraction in the shell (docs/shell-design.md 5.3 to 5.5, `docs/live-backdrop.md`): the source, the frames, the pacing
//! and the hand-overs between option B and refraction. [`mode`](super::mode) decides what to do; this file does it.
//!
//! # Pieces
//!
//! * Pure and tested here: [`Throttle`] (the 60 fps cap and the luma gate: a minimum interval between two actions and one
//!   deadline while one waits, nothing otherwise), the blur pinning ([`pinned_blur`], [`piece_params`], [`reserve_of`]),
//!   the size of the region the source delivers ([`reach_px`], [`grow_for`]) and the luma of the pieces
//!   ([`combine_luma`]).
//! * `impl GlassWindow`: the per-window refraction state ([`Refraction`]) and what the window does when the source wakes
//!   it, a deadline passes or the facts change. The app only feeds it ([`GlassWindow::set_refraction`],
//!   [`GlassWindow::set_fullscreen`], [`GlassWindow::set_monitor`]) and passes on the source's wake-ups
//!   ([`GlassWindow::on_backdrop_wake`]) and the deadlines ([`GlassWindow::backdrop_deadline`]).
//!
//! # What exists when
//!
//! * `glass.mode = dwm`: nothing. No source, no thread, no timer, no texture. The window is option B.
//! * Refraction wanted: one `ThumbnailMirror` per window with glass (its WinEvent thread and its capture pool sleep while
//!   nothing changes behind the glass). Option B keeps showing until the first frame of the source; then the scene gets
//!   full glass, a texture the size of the region, and `Mailbox` presents.
//! * One deadline at most per window, only while something waits: the next frame of a capped source, the first frame of a
//!   start, the next step of a scheme cross-fade, the next luma measurement.
//!
//! # Animated glass allocates nothing
//!
//! The resolved blur follows the glass size (`GlassParams::resolve`), so a glass that grows (the dock's magnification, a
//! label pill) would rebuild its blur chain on every frame. Every piece therefore pins sigma and decimation to the size
//! it will have at its largest (`bounds`, else its own size) and reserves the textures for that size
//! ([`piece_params`], [`reserve_of`]); `Scene::set_glass` then only rewrites uniforms.

use std::time::{Duration, Instant};

use dbb_glass::{scheme::mean_luma, GlassParams, SchemeMode, SchemeState, Shape};
use dbb_win::{
    backdrop::{
        BackdropFrame, BackdropSource, Decision, FrameCap, HideMode, MirrorOptions, Rect, Region, SourceContext,
        ThumbnailMirror, Wake,
    },
    monitor::MonitorInfo,
};

use super::{
    content::PieceData,
    look::{base_params, glass_params, Look},
    mode::{Action, Failure, Inputs, Machine, Phase},
    GlassWindow,
};

/// The glass redraws at most this often over busy content (owner decision, `docs/live-backdrop.md`).
pub const FPS_CAP: u32 = 60;
/// The scheme follows the backdrop at most this often (`dbb_glass::scheme`: "when the backdrop changes, never per frame").
pub const LUMA_FPS: u32 = 4;
/// One step of a scheme cross-fade.
const FADE_STEP: Duration = Duration::from_millis(16);
/// The region grows in steps of this many pixels, so a tiny change of the look does not change its size.
const GROW_STEP: u32 = 8;
/// A frame whose timer fired this much before its deadline is still due (timers round).
const SLACK: Duration = Duration::from_micros(500);

// --- pacing ------------------------------------------------------------------------------------------------------------

/// What [`Throttle::request`] says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Go {
    /// Do it now (and call [`Throttle::done`]).
    Now,
    /// Not yet: one deadline exists now, at this instant.
    Later(Instant),
    /// A deadline already exists; whatever is waiting is taken when it passes (frames coalesce in the source's mailbox).
    Queued,
}

/// A minimum interval between two actions, with the semantics of `dbb_win::backdrop::pacing` (LB4):
///
/// * the first action after a pause is never delayed;
/// * an action that comes sooner than one interval after the last waits for **one** deadline, however many requests
///   come meanwhile, and takes the newest content when it runs;
/// * with nothing waiting there is no deadline: an idle desktop stays idle.
#[derive(Clone, Copy, Debug)]
pub struct Throttle {
    cap: FrameCap,
    waiting: Option<Instant>,
}

impl Throttle {
    /// At most `fps` actions per second; 0 means no limit.
    pub fn new(fps: u32) -> Self {
        Self { cap: FrameCap::new(fps), waiting: None }
    }

    /// Something wants to run at `now`.
    pub fn request(&mut self, now: Instant) -> Go {
        if self.waiting.is_some() {
            return Go::Queued;
        }
        match self.cap.decide(now) {
            Decision::DrawNow => Go::Now,
            Decision::WaitUntil(deadline) => {
                self.waiting = Some(deadline);
                Go::Later(deadline)
            }
        }
    }

    /// The deadline of the waiting action, if one waits.
    pub fn deadline(&self) -> Option<Instant> {
        self.waiting
    }

    /// The waiting action may run at `now`.
    pub fn due(&self, now: Instant) -> bool {
        self.waiting.is_some_and(|d| now + SLACK >= d)
    }

    /// The action ran at `now`: the interval starts, nothing waits any more.
    pub fn done(&mut self, now: Instant) {
        self.cap.presented(now);
        self.waiting = None;
    }

    /// The waiting action is due at `now`: its deadline is spent (it never lingers in the past, which would keep the
    /// timer firing), and the caller runs it. `false` when nothing waits or it is not due yet.
    pub fn take_due(&mut self, now: Instant) -> bool {
        let due = self.due(now);
        if due {
            self.waiting = None;
        }
        due
    }

    /// Forget a waiting action (the source went away).
    pub fn cancel(&mut self) {
        self.waiting = None;
    }
}

// --- blur pinning, region -----------------------------------------------------------------------------------------------

/// Sigma and decimation of a piece's blur, resolved at `pin` (the largest size the piece takes) and held for every size
/// in between.
pub fn pinned_blur(look: &Look, pin: [f32; 2], radius: f32, dpi: u32) -> (f32, u32) {
    let r = base_params(look, pin, radius, dpi).resolve();
    (r.sigma_px, r.decimation)
}

/// The size a piece's blur is pinned at: its bounds when it has them (the magnifying dock), else its own size.
fn pin_size(p: &PieceData) -> [f32; 2] {
    let r = p.bounds.unwrap_or(p.rect);
    [r.w, r.h]
}

/// The full glass of a piece with its blur pinned (see the module docs). `room`: distance from the piece to the edge of
/// the backdrop texture, `look::glass_params`.
pub(super) fn piece_params(look: &Look, p: &PieceData, dpi: u32, room: i32) -> Option<GlassParams> {
    let (sigma, decimation) = pinned_blur(look, pin_size(p), p.radius, dpi);
    glass_params(look, [p.rect.w, p.rect.h], p.radius, dpi, room).map(|g| g.with_blur(sigma, decimation))
}

/// The draw size the blur textures of piece `p` are reserved for (`Scene::reserve_glass`): that of its bounds. `None`
/// without bounds: the textures then fit the first size and grow once per larger size.
pub(super) fn reserve_of(look: &Look, p: &PieceData, dpi: u32, room: i32) -> Option<[u32; 2]> {
    let b = p.bounds?;
    let (sigma, decimation) = pinned_blur(look, [b.w, b.h], p.radius, dpi);
    let g = glass_params(look, [b.w, b.h], p.radius, dpi, room)?.with_blur(sigma, decimation);
    Some(g.resolve().draw_size)
}

/// How far the backdrop must reach beyond the window for every piece: the draw margin of the largest glass plus what its
/// blur reads beyond the draw rect. 0 without glass.
pub(super) fn reach_px(look: &Look, pieces: &[PieceData], dpi: u32) -> u32 {
    pieces
        .iter()
        .filter_map(|p| {
            let big = pin_size(p);
            if !(big[0] >= 1.0 && big[1] >= 1.0) {
                return None;
            }
            let (sigma, decimation) = pinned_blur(look, big, p.radius, dpi);
            let r = base_params(look, big, p.radius, dpi).with_blur(sigma, decimation).resolve();
            Some(r.margin + r.blur_reach_px())
        })
        .max()
        .unwrap_or(0)
}

/// [`reach_px`] rounded up to a multiple of [`GROW_STEP`]: how many pixels the window grows on every side to make the
/// region the source delivers. 0 only without glass.
pub(super) fn grow_for(look: &Look, pieces: &[PieceData], dpi: u32) -> u32 {
    let reach = reach_px(look, pieces, dpi);
    if reach == 0 {
        return 0;
    }
    reach.div_ceil(GROW_STEP) * GROW_STEP
}

/// The region of the virtual desktop for a window rectangle grown by `grow` on every side.
pub fn region_of(window: Rect, grow: u32) -> Region {
    let g = i32::try_from(grow).unwrap_or(0);
    Region {
        x: window.left - g,
        y: window.top - g,
        w: (window.width().max(1) as u32).saturating_add(2 * grow),
        h: (window.height().max(1) as u32).saturating_add(2 * grow),
    }
}

/// The mean luma of several pieces, each weighted by its area. `None` without a sample.
pub fn combine_luma(samples: &[(f32, f32)]) -> Option<f32> {
    let weight: f32 = samples.iter().map(|(_, w)| *w).sum();
    (weight > 0.0).then(|| samples.iter().map(|(l, w)| l * w).sum::<f32>() / weight)
}

// --- the state of one window ---------------------------------------------------------------------------------------------

/// What happened, for the log and the tests.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stats {
    /// Sources made (`StartSource`).
    pub started: u64,
    /// Sources destroyed (`StopSource`).
    pub stopped: u64,
    /// Hand-overs from option B to refraction.
    pub hand_overs: u64,
    /// Source frames drawn.
    pub drawn: u64,
    /// Source frames dropped because their region was not the current one.
    pub stale: u64,
}

/// The refraction state of one glass window.
pub struct Refraction {
    machine: Machine,
    source: Option<ThumbnailMirror>,
    monitor: Option<MonitorInfo>,
    /// The monitor the running source was started for.
    source_monitor: Option<MonitorInfo>,
    setting: bool,
    env_ok: bool,
    fullscreen: bool,
    /// What the source delivers now (and the glass's texture must be as big as).
    region: Option<Region>,
    /// The region's growth beyond the window.
    grow: u32,
    pace: Throttle,
    luma_gate: Throttle,
    scheme: SchemeState,
    /// The next step of a scheme cross-fade.
    fade_due: Option<Instant>,
    /// The first frame, taken and waiting for its hand-over.
    first: Option<BackdropFrame>,
    /// Refraction has been presented since the hand-over: the DWM sprites may go.
    shown: bool,
    /// The scheme in use changed since the app last asked ([`GlassWindow::take_look_changed`]).
    look_changed: bool,
    stats: Stats,
}

impl Default for Refraction {
    fn default() -> Self {
        Self {
            machine: Machine::default(),
            source: None,
            monitor: None,
            source_monitor: None,
            setting: false,
            env_ok: true,
            fullscreen: false,
            region: None,
            grow: 0,
            pace: Throttle::new(FPS_CAP),
            luma_gate: Throttle::new(LUMA_FPS),
            scheme: SchemeState::new(1.0),
            fade_due: None,
            first: None,
            shown: false,
            look_changed: false,
            stats: Stats::default(),
        }
    }
}

impl Refraction {
    /// Refraction is on screen.
    pub fn live(&self) -> bool {
        self.machine.is_live()
    }

    /// The DWM sprites stay hidden: refraction is live and has been presented.
    pub fn hides_sprites(&self) -> bool {
        self.machine.is_live() && self.shown
    }

    /// The scheme the glass is drawn with while refraction follows the backdrop, `None` otherwise.
    fn live_scheme(&self, look: &Look) -> Option<f32> {
        (self.machine.is_live() && look.scheme_auto).then(|| self.scheme.value())
    }

    pub fn stats(&self) -> Stats {
        self.stats
    }

    pub fn phase(&self) -> Phase {
        self.machine.phase()
    }

    /// The running source, if any.
    pub(super) fn source_mut(&mut self) -> Option<&mut ThumbnailMirror> {
        self.source.as_mut()
    }

    pub(super) fn shown(&self) -> bool {
        self.shown
    }

    pub(super) fn set_shown(&mut self, shown: bool) {
        self.shown = shown;
    }

    pub(super) fn look_changed(&self) -> bool {
        self.look_changed
    }

    pub(super) fn set_look_changed(&mut self, changed: bool) {
        self.look_changed = changed;
    }

    /// A retry trigger: forgets a failure and says what to do about it.
    pub(super) fn retry_actions(&mut self, now: Instant) -> Vec<Action> {
        self.machine.retry(now)
    }

    /// The earliest instant something here needs the thread: the next capped frame, the first-frame deadline, the next
    /// fade step or luma measurement. `None` when nothing waits: the window sleeps.
    pub fn deadline(&self) -> Option<Instant> {
        [self.pace.deadline(), self.machine.deadline(), self.fade_due, self.luma_gate.deadline()].into_iter().flatten().min()
    }
}

impl GlassWindow {
    // --- what the app tells the window ------------------------------------------------------------------------------

    /// `glass.mode` and the environment: `setting` is "refraction is on", `env_ok` is false under transparency off, high
    /// contrast or energy saver.
    pub fn set_refraction(&mut self, setting: bool, env_ok: bool) {
        if (self.refraction.setting, self.refraction.env_ok) != (setting, env_ok) {
            self.refraction.setting = setting;
            self.refraction.env_ok = env_ok;
            self.refraction_sync();
        }
    }

    /// A fullscreen app covers (or stops covering) the monitor of this window: option B while it runs.
    pub fn set_fullscreen(&mut self, on: bool) {
        if self.refraction.fullscreen != on {
            self.refraction.fullscreen = on;
            self.refraction_sync();
        }
    }

    /// The monitor the window is on, for the source. A running source for another monitor is started again.
    pub fn set_monitor(&mut self, monitor: Option<MonitorInfo>) {
        if self.refraction.monitor == monitor {
            return;
        }
        self.refraction.monitor = monitor;
        let moved = self.refraction.source.is_some() && self.refraction.source_monitor != monitor;
        if moved {
            log::info!("refraction {:#x}: the monitor changed, the source starts again", self.hwnd());
            let now = Instant::now();
            let stop = self.refraction.machine.fail(Failure::SourceError);
            self.run(stop, now);
            let retry = self.refraction.machine.retry(now);
            self.run(retry, now);
        }
        self.refraction_sync();
    }

    /// A retry trigger (unlock, display change, a system change): a failed source starts again.
    pub fn retry_refraction(&mut self) {
        let now = Instant::now();
        let actions = self.refraction.machine.retry(now);
        self.run(actions, now);
        self.refraction_sync();
    }

    /// The scheme in use changed because the backdrop did (the app redraws what depends on it). Cleared by the call.
    pub fn take_look_changed(&mut self) -> bool {
        std::mem::take(&mut self.refraction.look_changed)
    }

    /// Where refraction stands (tests, the log).
    pub fn refraction_phase(&self) -> Phase {
        self.refraction.machine.phase()
    }

    /// What refraction did so far.
    pub fn refraction_stats(&self) -> Stats {
        self.refraction.stats
    }

    /// The next instant [`on_backdrop_deadline`](Self::on_backdrop_deadline) must run; `None` while nothing waits.
    pub fn backdrop_deadline(&self) -> Option<Instant> {
        self.refraction.deadline()
    }

    // --- the source wakes the thread ---------------------------------------------------------------------------------

    /// The source has a frame (or its capture closed). Draws it now, or leaves it in the source's mailbox for the one
    /// deadline of the 60 fps cap.
    pub fn on_backdrop_wake(&mut self) {
        let now = Instant::now();
        if self.refraction.source.as_ref().is_some_and(|s| s.counters().is_closed()) {
            log::warn!("refraction {:#x}: the capture closed (secure desktop or the mirror window went away)", self.hwnd());
            let actions = self.refraction.machine.fail(Failure::CaptureClosed);
            self.run(actions, now);
            return;
        }
        match self.refraction.machine.phase() {
            Phase::Starting { .. } => self.take_and_draw(now),
            Phase::Live => {
                if self.refraction.pace.request(now) == Go::Now {
                    self.take_and_draw(now);
                }
            }
            // A suspended or absent source delivers nothing; a frame that raced the suspension is dropped.
            Phase::Paused | Phase::Dwm => {}
        }
    }

    /// A deadline of [`backdrop_deadline`](Self::backdrop_deadline) passed.
    pub fn on_backdrop_deadline(&mut self) {
        let now = Instant::now();
        let actions = self.refraction.machine.tick(now);
        if !actions.is_empty() {
            log::warn!("refraction {:#x}: no frame from the source in time; option B stays", self.hwnd());
            self.run(actions, now);
        }
        if self.refraction.pace.take_due(now) {
            self.take_and_draw(now);
        }
        if self.refraction.fade_due.is_some_and(|d| now + SLACK >= d) {
            self.step_fade(now);
        }
        if self.refraction.luma_gate.take_due(now) {
            self.refraction.luma_gate.done(now);
            self.measure_scheme(now);
        }
    }

    // --- following the facts ----------------------------------------------------------------------------------------

    /// Brings the mode up to date with the setting, the environment, the GPU, the pieces and the window: starts, hands
    /// over, pauses or stops the source as `mode` says, and keeps the source's region on the window. Cheap when nothing
    /// changed (called at the start and the end of every `draw`).
    pub(super) fn refraction_sync(&mut self) {
        let now = Instant::now();
        let r = &self.refraction;
        let inputs = Inputs {
            setting: r.setting,
            has_glass: self.content.pieces.iter().any(|p| p.rect.w >= 1.0 && p.rect.h >= 1.0),
            env_ok: r.env_ok && self.look.paint == super::look::Paint::Glass,
            fullscreen: r.fullscreen,
            ready: self.render.is_some() && r.monitor.is_some(),
        };
        if inputs != r.machine.inputs() {
            let actions = self.refraction.machine.set_inputs(inputs, now);
            self.run(actions, now);
        }
        self.follow_region(now);
    }

    /// The region the source should deliver now, from the window and the pieces; `None` without a source.
    fn wanted_region(&self) -> Option<(Region, u32)> {
        if !self.refraction.machine.has_source() {
            return None;
        }
        let grow = grow_for(&self.look, &self.content.pieces, self.dpi);
        Some((region_of(self.rect, grow), grow))
    }

    /// Keeps the source's region on the window: a move retargets it, a new size makes refraction hand over again.
    fn follow_region(&mut self, now: Instant) {
        let Some((region, grow)) = self.wanted_region() else { return };
        let Some(old) = self.refraction.region else { return };
        if old == region {
            return;
        }
        let resized = (old.w, old.h) != (region.w, region.h);
        self.refraction.region = Some(region);
        self.refraction.grow = grow;
        let Some(source) = self.refraction.source.as_mut() else { return };
        if let Err(e) = source.set_region(region) {
            log::warn!("refraction {:#x}: the source cannot follow the window: {e}", self.hwnd());
            let actions = self.refraction.machine.fail(Failure::SourceError);
            self.run(actions, now);
            return;
        }
        if resized {
            let actions = self.refraction.machine.region_resized(now);
            self.run(actions, now);
        }
    }

    /// The GPU device went away (or the render was lost): the source's textures live on it, so refraction ends here. The
    /// render is rebuilt in option B right after, which makes the `ShowDwm` of the machine's answer unnecessary: only the
    /// source is stopped. The failure is not latched past the next retry trigger (`refresh` is one).
    pub(super) fn refraction_device_gone(&mut self) {
        let actions = self.refraction.machine.fail(Failure::SourceError);
        if actions.contains(&Action::StopSource) {
            self.stop_source();
        }
        self.refraction.shown = false;
        self.sprites_stale = true;
    }

    /// Does what the mode machine says, in order.
    pub(super) fn run(&mut self, actions: Vec<Action>, now: Instant) {
        for action in actions {
            match action {
                Action::StartSource => self.start_source(now),
                Action::ResumeSource => self.resume_source(now),
                Action::HandOver => self.hand_over(now),
                Action::ShowDwm => self.show_dwm(),
                Action::SuspendSource => {
                    if let Some(s) = self.refraction.source.as_mut() {
                        s.suspend();
                    }
                    self.refraction.pace.cancel();
                    self.refraction.first = None;
                }
                Action::StopSource => self.stop_source(),
            }
        }
        // A start (or a resume, or a new hand-over) owes a first frame within two seconds: the app arms its one deadline
        // timer when it hears of it. Actions also come out of `draw`, which the app does not follow with a timer check.
        if self.refraction.machine.deadline().is_some() {
            crate::msgs::post_backdrop();
        }
    }

    /// Makes the mirror under this window and starts it; the window keeps showing option B.
    fn start_source(&mut self, now: Instant) {
        let (Some(monitor), Some(render)) = (self.refraction.monitor, self.render.as_ref()) else {
            let actions = self.refraction.machine.fail(Failure::SourceError);
            self.run(actions, now);
            return;
        };
        let grow = grow_for(&self.look, &self.content.pieces, self.dpi);
        let region = region_of(self.rect, grow);
        let ctx = SourceContext {
            monitor,
            glass_hwnd: self.hwnd(),
            own_windows: self.hwnds().to_vec(),
            hide: HideMode::Cloak,
            wake: Wake::new(crate::msgs::post_backdrop),
            gpu: Some(render.gpu_handles()),
            options: MirrorOptions::default(),
            tap: None,
        };
        let mut mirror = ThumbnailMirror::new();
        match mirror.start(&ctx, region) {
            Ok(()) => {
                log::info!("refraction {:#x}: source started, region {}x{} (grow {grow})", self.hwnd(), region.w, region.h);
                self.refraction.source = Some(mirror);
                self.refraction.source_monitor = Some(monitor);
                self.refraction.region = Some(region);
                self.refraction.grow = grow;
                self.refraction.stats.started += 1;
                self.refraction.scheme = SchemeState::new(self.app_look.scheme);
            }
            Err(e) => {
                log::warn!("refraction {:#x}: the source did not start: {e}; option B stays until the next trigger", self.hwnd());
                let actions = self.refraction.machine.fail(Failure::SourceError);
                self.run(actions, now);
            }
        }
    }

    fn resume_source(&mut self, now: Instant) {
        let Some(source) = self.refraction.source.as_mut() else {
            let actions = self.refraction.machine.fail(Failure::SourceError);
            self.run(actions, now);
            return;
        };
        if let Err(e) = source.resume() {
            log::warn!("refraction {:#x}: the source did not resume: {e}", self.hwnd());
            let actions = self.refraction.machine.fail(Failure::SourceError);
            self.run(actions, now);
        }
    }

    /// What the source counted and which windows it shows behind the glass, for the log when it ends.
    fn describe_source(&self) -> String {
        use dbb_win::backdrop::windows_set::class_name;
        let Some(source) = self.refraction.source.as_ref() else { return String::new() };
        let c = source.counters();
        let o = std::sync::atomic::Ordering::Relaxed;
        let windows = source
            .tracker()
            .and_then(|t| {
                t.last_list.lock().ok().map(|list| {
                    list.iter()
                        .map(|w| format!("{:#x} {} {}x{} at {},{}", w.hwnd, class_name(w.hwnd), w.rect.width(), w.rect.height(), w.rect.left, w.rect.top))
                        .collect::<Vec<_>>()
                        .join("; ")
                })
            })
            .unwrap_or_default();
        format!(
            "os frames {}, published {}, clean {}, skipped {}, size mismatches {}; drawn {}, stale {}; windows behind: [{windows}]",
            c.os_frames.load(o),
            c.published.load(o),
            c.clean.load(o),
            c.skipped.load(o),
            c.size_mismatch.load(o),
            self.refraction.stats.drawn,
            self.refraction.stats.stale,
        )
    }

    /// Destroys the source: its windows, its threads, its sessions. The window is already option B (or never left it).
    pub(super) fn stop_source(&mut self) {
        if self.refraction.source.is_some() {
            log::info!("refraction {:#x}: source stops: {}", self.hwnd(), self.describe_source());
        }
        if let Some(mut source) = self.refraction.source.take() {
            source.stop();
            self.refraction.stats.stopped += 1;
        }
        self.refraction.source_monitor = None;
        self.refraction.region = None;
        self.refraction.first = None;
        self.refraction.pace.cancel();
        self.refraction.luma_gate.cancel();
        self.refraction.fade_due = None;
        self.apply_scheme();
    }

    // --- frames -----------------------------------------------------------------------------------------------------

    /// Takes the newest frame of the source and draws it (or keeps it for the hand-over). A frame of another region than
    /// the current one is stale (the window moved after it was captured) and is dropped.
    fn take_and_draw(&mut self, now: Instant) {
        let Some(frame) = self.refraction.source.as_mut().and_then(BackdropSource::take) else { return };
        if self.refraction.region != Some(frame.region) {
            self.refraction.stats.stale += 1;
            return;
        }
        match self.refraction.machine.phase() {
            Phase::Starting { .. } => {
                self.refraction.first = Some(frame);
                let actions = self.refraction.machine.first_frame();
                self.run(actions, now);
            }
            Phase::Live => {
                let uploaded = self.render.as_mut().is_some_and(|r| r.upload(frame));
                if uploaded {
                    self.refraction.pace.done(now);
                    self.backdrop_new = true;
                    self.draw_frame();
                    self.refraction.stats.drawn += 1;
                    self.note_backdrop_changed(now);
                }
            }
            Phase::Paused | Phase::Dwm => {}
        }
    }

    /// The first frame is here: full glass items over the new backdrop texture, draw and present, then the sprites go.
    fn hand_over(&mut self, now: Instant) {
        let Some(frame) = self.refraction.first.take() else { return };
        let grow = self.refraction.grow;
        let Some(render) = self.render.as_mut() else { return };
        render.enter_refraction(grow);
        if !render.upload(frame) {
            let actions = self.refraction.machine.fail(Failure::SourceError);
            self.run(actions, now);
            return;
        }
        self.refraction.shown = false;
        self.refraction.stats.hand_overs += 1;
        self.refraction.pace.done(now);
        // The scheme for the first frame, measured now: nothing to cross-fade from.
        self.refraction.luma_gate.done(now);
        self.measure_scheme(now);
        self.backdrop_new = true;
        self.dirty = true;
        self.draw_frame();
        log::info!("refraction {:#x}: live", self.hwnd());
    }

    /// Back to option B: the sprites show again, the scene gets overlay-only glass, `AutoVsync`.
    fn show_dwm(&mut self) {
        self.refraction.shown = false;
        self.refraction.fade_due = None;
        if let Some(render) = self.render.as_mut() {
            render.leave_refraction();
        }
        // The scheme in use goes back to the app's: the content follows it.
        self.apply_scheme();
        self.dirty = true;
        self.sprites_stale = true;
        self.draw_frame();
    }

    /// A new backdrop frame is on the glass: the scheme may need to follow it.
    fn note_backdrop_changed(&mut self, now: Instant) {
        if !self.look.scheme_auto {
            return;
        }
        match self.refraction.luma_gate.request(now) {
            Go::Now => {
                self.refraction.luma_gate.done(now);
                self.measure_scheme(now);
            }
            Go::Later(_) | Go::Queued => {}
        }
    }

    /// Reads the backdrop under the pieces back (small rectangles, at most `LUMA_FPS` times a second) and gives the scheme
    /// state the mean luma.
    fn measure_scheme(&mut self, now: Instant) {
        if !self.look.scheme_auto || !self.refraction.machine.is_live() {
            return;
        }
        let Some(render) = self.render.as_ref() else { return };
        let grow = self.refraction.grow as i32;
        let mut samples = Vec::new();
        for p in &self.content.pieces {
            let s = super::look::Snapped::of(p.rect);
            if s.w < 1 || s.h < 1 {
                continue;
            }
            let Some(bgra) = render.read_backdrop_rect([s.left + grow, s.top + grow, s.w, s.h]) else { continue };
            let shape = Shape { half_w: s.w as f32 / 2.0, half_h: s.h as f32 / 2.0, radius: p.radius };
            if let Some(l) = mean_luma(&bgra, [s.w as u32, s.h as u32], shape) {
                samples.push((l, (s.w * s.h) as f32));
            }
        }
        let Some(luma) = combine_luma(&samples) else { return };
        self.refraction.scheme.measure(luma);
        if self.refraction.scheme.retarget(SchemeMode::Auto, now) {
            self.refraction.fade_due = self.refraction.scheme.animating().then_some(now + FADE_STEP);
            self.apply_scheme();
        }
    }

    /// One step of a scheme cross-fade.
    fn step_fade(&mut self, now: Instant) {
        self.refraction.scheme.advance(now);
        self.refraction.fade_due = self.refraction.scheme.animating().then_some(now + FADE_STEP);
        self.apply_scheme();
        self.draw_frame();
    }

    /// The look in use: the app's, with the scheme of the backdrop while refraction is live and the scheme is `auto`.
    pub(super) fn apply_scheme(&mut self) {
        let mut look = self.app_look;
        if let Some(s) = self.refraction.live_scheme(&look) {
            look.scheme = s;
        }
        if look != self.look {
            self.look = look;
            self.dirty = true;
            self.refraction.look_changed = true;
        }
    }
}

// --- tests --------------------------------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use dbb_glass::RectF;

    fn at(ms: u64, t0: Instant) -> Instant {
        t0 + Duration::from_millis(ms)
    }

    fn piece(w: f32, h: f32, bounds: Option<RectF>) -> PieceData {
        PieceData { rect: RectF { x: 10.0, y: 9.0, w, h }, radius: h * 0.34, bounds }
    }

    fn dock_bounds(w: f32, h: f32) -> RectF {
        RectF { x: 0.0, y: 9.0, w, h }
    }

    // pacing

    #[test]
    fn the_first_frame_after_a_pause_is_never_delayed_and_sooner_ones_share_one_deadline() {
        let t0 = Instant::now();
        let mut t = Throttle::new(FPS_CAP);
        assert_eq!(t.request(t0), Go::Now, "the first one");
        t.done(t0);
        assert_eq!(t.deadline(), None, "nothing waits: no timer");
        let interval = Duration::from_secs_f64(1.0 / 60.0);
        // A 280 fps source: three more wake-ups inside the interval.
        assert_eq!(t.request(at(4, t0)), Go::Later(t0 + interval));
        assert_eq!(t.request(at(8, t0)), Go::Queued, "no second timer");
        assert_eq!(t.request(at(12, t0)), Go::Queued);
        assert_eq!(t.deadline(), Some(t0 + interval));
        assert!(!t.due(at(8, t0)));
        assert!(t.due(t0 + interval));
        t.done(t0 + interval);
        assert_eq!(t.deadline(), None, "the timer exists only while a frame waits");
        // A wake-up long after: drawn at once.
        assert_eq!(t.request(at(1000, t0)), Go::Now);
    }

    #[test]
    fn a_timer_that_fires_a_hair_early_is_still_due() {
        let t0 = Instant::now();
        let mut t = Throttle::new(FPS_CAP);
        t.done(t0);
        let Go::Later(d) = t.request(at(1, t0)) else { panic!("waits") };
        assert!(t.due(d - Duration::from_micros(400)));
        assert!(!t.due(d - Duration::from_millis(2)));
    }

    #[test]
    fn a_capped_source_never_exceeds_sixty_a_second() {
        let t0 = Instant::now();
        let mut t = Throttle::new(FPS_CAP);
        let (mut drawn, mut timers) = (0u32, 0u32);
        // A 280 Hz source for two seconds; the thread wakes for each frame and at each deadline.
        let step = Duration::from_micros(3571);
        let mut now = t0;
        while now < t0 + Duration::from_secs(2) {
            match t.request(now) {
                Go::Now => {
                    t.done(now);
                    drawn += 1;
                }
                Go::Later(_) => timers += 1,
                Go::Queued => {}
            }
            let next = now + step;
            now = match t.deadline() {
                Some(d) if d < next => {
                    if t.due(d) {
                        t.done(d);
                        drawn += 1;
                    }
                    next
                }
                _ => next,
            };
        }
        assert!((118..=122).contains(&drawn), "{drawn} frames in 2 s");
        assert!(timers <= drawn, "at most one timer per frame: {timers}");
    }

    #[test]
    fn a_spent_deadline_does_not_linger_in_the_past() {
        let t0 = Instant::now();
        let mut t = Throttle::new(FPS_CAP);
        t.done(t0);
        let Go::Later(d) = t.request(at(2, t0)) else { panic!("waits") };
        assert!(!t.take_due(at(5, t0)), "not due yet: it keeps waiting");
        assert_eq!(t.deadline(), Some(d));
        assert!(t.take_due(d), "due");
        assert_eq!(t.deadline(), None, "taken even if the frame turns out to be gone: the timer is not re-armed in the past");
        assert!(!t.take_due(d), "once");
    }

    #[test]
    fn an_idle_source_leaves_no_deadline() {
        let t = Throttle::new(FPS_CAP);
        assert_eq!(t.deadline(), None);
        assert!(!t.due(Instant::now()));
    }

    #[test]
    fn the_luma_gate_allows_four_a_second() {
        let t0 = Instant::now();
        let mut g = Throttle::new(LUMA_FPS);
        assert_eq!(g.request(t0), Go::Now);
        g.done(t0);
        assert_eq!(g.request(at(100, t0)), Go::Later(at(250, t0)));
        assert_eq!(g.request(at(200, t0)), Go::Queued);
    }

    // the state of a window that never asked for refraction (option B, the default)

    #[test]
    fn a_window_in_option_b_has_no_source_no_deadline_and_keeps_its_sprites() {
        let r = Refraction::default();
        assert_eq!(r.phase(), Phase::Dwm);
        assert!(!r.live() && !r.hides_sprites());
        assert_eq!(r.deadline(), None, "no timer: the thread sleeps");
        assert_eq!(r.stats(), Stats::default(), "nothing was ever started");
        assert!(r.source.is_none(), "the source does not exist");
    }

    #[test]
    fn the_earliest_of_the_waiting_deadlines_is_the_one_the_timer_is_set_for() {
        let t0 = Instant::now();
        let mut r = Refraction { fade_due: Some(t0 + Duration::from_millis(30)), ..Refraction::default() };
        assert_eq!(r.deadline(), Some(t0 + Duration::from_millis(30)));
        r.pace.done(t0);
        let Go::Later(d) = r.pace.request(t0 + Duration::from_millis(2)) else { panic!("waits") };
        assert_eq!(r.deadline(), Some(d), "the frame cap is sooner than the fade");
        r.pace.cancel();
        r.fade_due = None;
        assert_eq!(r.deadline(), None);
    }

    #[test]
    fn a_start_that_waits_for_its_first_frame_owes_a_deadline() {
        let t0 = Instant::now();
        let mut r = Refraction::default();
        let on = Inputs { setting: true, has_glass: true, env_ok: true, fullscreen: false, ready: true };
        assert_eq!(r.machine.set_inputs(on, t0), vec![Action::StartSource]);
        assert_eq!(r.deadline(), Some(t0 + super::super::mode::FIRST_FRAME_DEADLINE));
        r.machine.first_frame();
        assert_eq!(r.deadline(), None, "a live window with nothing changing behind it sleeps: 0 frames, 0 wake-ups");
    }

    // pinning

    #[test]
    fn a_pinned_blur_is_the_same_for_every_size_of_an_animated_glass() {
        let look = Look::default();
        let big = piece(520.0, 60.0, Some(dock_bounds(520.0, 60.0)));
        let (sigma, dec) = pinned_blur(&look, [520.0, 60.0], big.radius, 96);
        // The glass at rest is narrower; its height is the same, but also try a glass whose height changes.
        for (w, h) in [(300.0, 60.0), (410.0, 60.0), (520.0, 60.0), (480.0, 52.0), (500.0, 44.0)] {
            let p = piece(w, h, big.bounds);
            let g = piece_params(&look, &p, 96, 40).expect("fits");
            let r = g.resolve();
            assert!((r.sigma_px - sigma).abs() < 1e-3, "{w}x{h}: sigma {} vs {sigma}", r.sigma_px);
            assert_eq!(r.decimation, dec, "{w}x{h}");
        }
    }

    #[test]
    fn without_pinning_the_blur_follows_the_size_which_is_what_pinning_prevents() {
        let look = Look::default();
        let a = base_params(&look, [300.0, 60.0], 20.0, 96).resolve().sigma_px;
        let b = base_params(&look, [300.0, 44.0], 20.0, 96).resolve().sigma_px;
        assert!((a - b).abs() > 0.01, "the resolved sigma follows the height: {a} vs {b}");
    }

    #[test]
    fn a_piece_with_bounds_reserves_the_draw_size_of_its_bounds() {
        let look = Look::default();
        let p = piece(300.0, 60.0, Some(dock_bounds(520.0, 60.0)));
        let res = reserve_of(&look, &p, 96, 40).expect("bounds give a reserve");
        let at_bounds = piece_params(&look, &piece(520.0, 60.0, p.bounds), 96, 40).unwrap().resolve().draw_size;
        assert_eq!(res, at_bounds);
        assert!(res[0] >= 520, "{res:?}");
        assert_eq!(reserve_of(&look, &piece(300.0, 60.0, None), 96, 40), None, "no bounds, no reserve");
    }

    #[test]
    fn the_region_reaches_far_enough_for_the_largest_glass_and_its_blur() {
        let look = Look::default();
        let p = piece(300.0, 60.0, Some(dock_bounds(520.0, 60.0)));
        let reach = reach_px(&look, std::slice::from_ref(&p), 96);
        let g = piece_params(&look, &piece(520.0, 60.0, p.bounds), 96, 40).unwrap().resolve();
        assert_eq!(reach, g.margin + g.blur_reach_px());
        let grow = grow_for(&look, std::slice::from_ref(&p), 96);
        assert!(grow >= reach && grow.is_multiple_of(GROW_STEP) && grow < reach + GROW_STEP, "grow {grow}, reach {reach}");
        // Frosted glass blurs farther.
        let frosted = Look { appearance: 1.0, ..look };
        assert!(reach_px(&frosted, std::slice::from_ref(&p), 96) > reach);
        assert_eq!(grow_for(&look, &[], 96), 0, "no glass, no region");
    }

    #[test]
    fn the_region_is_the_window_grown_on_every_side() {
        let w = Rect { left: 100, top: 1300, right: 900, bottom: 1440 };
        let r = region_of(w, 24);
        assert_eq!((r.x, r.y, r.w, r.h), (76, 1276, 848, 188));
        assert_eq!((r.right(), r.bottom()), (924, 1464), "it may reach past the monitor: the source repeats the edge");
    }

    #[test]
    fn luma_of_several_pieces_is_weighted_by_area() {
        assert_eq!(combine_luma(&[]), None);
        assert_eq!(combine_luma(&[(0.2, 0.0)]), None);
        let l = combine_luma(&[(1.0, 300.0), (0.0, 100.0)]).unwrap();
        assert!((l - 0.75).abs() < 1e-6, "{l}");
    }
}

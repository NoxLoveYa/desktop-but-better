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
        BackdropFrame, BackdropSource, Decision, FrameCap, HideMode, MirrorOptions, Rect, Region,
        SourceContext, ThumbnailMirror, Wake,
    },
    monitor::MonitorInfo,
};

use super::{
    content::PieceData,
    gpu::ReadState,
    look::{base_params, flat_glass_params, flatten, glass_params, Look},
    mode::{Action, Failure, Inputs, Machine, Phase},
    GlassWindow,
};

/// The glass redraws at most this often over busy content (owner decision, `docs/live-backdrop.md`).
pub const FPS_CAP: u32 = 60;
/// The scheme follows the backdrop at most this often (`dbb_glass::scheme`: "when the backdrop changes, never per frame").
pub const LUMA_FPS: u32 = 4;
/// One step of a scheme cross-fade.
const FADE_STEP: Duration = Duration::from_millis(16);
/// A dock animation frame is expected within this long of the last one (three 60 Hz frames).
const ANIMATION_FRAME_GRACE: Duration = Duration::from_millis(50);
/// A luma read that is not done yet is looked at again after this long (a few copies of a few pixels: it is done in
/// well under a millisecond of GPU time).
const READ_POLL: Duration = Duration::from_millis(3);
/// A luma read still not done after this many looks is given up (the next luma deadline asks again).
const READ_POLLS_MAX: u32 = 40;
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
        Self {
            cap: FrameCap::new(fps),
            waiting: None,
        }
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

/// What a dock animation means for the backdrop frames. The animation presents a frame at every compositor frame, so a
/// backdrop frame that arrives meanwhile is only uploaded and rides on the next of them. That tick may never come (the
/// animator was cancelled outside a frame: a slide cut, animations switched off, a drag cancelled), so the draw is also
/// owed at a deadline: the end of the grace period.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Animating {
    /// The animation is expected to present a frame before this instant.
    until: Option<Instant>,
    /// A backdrop frame was uploaded and not drawn: draw it at this instant if the animation has not by then.
    draw_due: Option<Instant>,
}

impl Animating {
    /// The animation presented a frame at `now` (`on`), or ended.
    fn set(&mut self, on: bool, now: Instant) {
        self.until = on.then(|| now + ANIMATION_FRAME_GRACE);
        // A draw that is still owed stays owed: the last frame of the animation normally presents it (the deadline
        // then finds nothing new), and if it does not, the deadline does.
    }

    /// A backdrop frame was uploaded at `now`: `true` when the animation's next frame presents it (a deadline is kept
    /// for the case that frame never comes), `false` when it must be drawn now.
    fn defers(&mut self, now: Instant) -> bool {
        match self.until {
            Some(until) if now < until => {
                self.draw_due = Some(until);
                true
            }
            _ => false,
        }
    }

    /// The instant a deferred draw is owed, if one is.
    fn deadline(&self) -> Option<Instant> {
        self.draw_due
    }

    /// The deferred draw is due at `now` and nothing presented it: `true` once, then the caller draws. While the
    /// animation still runs (its frames push `until` forward) the draw is deferred again instead.
    fn take_due(&mut self, now: Instant) -> bool {
        let Some(due) = self.draw_due else {
            return false;
        };
        if now + SLACK < due {
            return false;
        }
        match self.until {
            Some(until) if now < until => {
                self.draw_due = Some(until);
                false
            }
            _ => {
                self.draw_due = None;
                true
            }
        }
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
    let size = [p.rect.w, p.rect.h];
    let params = if p.flat {
        flat_glass_params(look, size, p.radius, dpi, room)
    } else {
        glass_params(look, size, p.radius, dpi, room)
    };
    params.map(|g| g.with_blur(sigma, decimation))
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
pub(super) fn reach_px<'a>(
    look: &Look,
    pieces: impl IntoIterator<Item = &'a PieceData>,
    dpi: u32,
) -> u32 {
    pieces
        .into_iter()
        .filter_map(|p| {
            let big = pin_size(p);
            if !(big[0] >= 1.0 && big[1] >= 1.0) {
                return None;
            }
            let (sigma, decimation) = pinned_blur(look, big, p.radius, dpi);
            let base = base_params(look, big, p.radius, dpi);
            let r = if p.flat { flatten(base) } else { base }
                .with_blur(sigma, decimation)
                .resolve();
            Some(r.margin + r.blur_reach_px())
        })
        .max()
        .unwrap_or(0)
}

/// [`reach_px`] rounded up to a multiple of [`GROW_STEP`]: how many pixels the window grows on every side to make the
/// region the source delivers. 0 only without glass.
pub(super) fn grow_for<'a>(
    look: &Look,
    pieces: impl IntoIterator<Item = &'a PieceData>,
    dpi: u32,
) -> u32 {
    let reach = reach_px(look, pieces, dpi);
    if reach == 0 {
        return 0;
    }
    reach.div_ceil(GROW_STEP) * GROW_STEP
}

/// The window has glass for the mode machine: a piece with an area, or the piece it keeps its source for (`keep_glass`),
/// which holds the source through the moments when no piece is drawn.
fn has_glass(pieces: &[PieceData], keep: Option<&PieceData>) -> bool {
    keep.is_some() || pieces.iter().any(|p| p.rect.w >= 1.0 && p.rect.h >= 1.0)
}

/// The pieces whose backdrop the scheme is measured from: every piece but those that lie wholly inside a flat panel (the
/// top bar's strip). The panel's rectangle already holds their pixels; read again as pieces of their own, a plate would
/// weigh its area twice and pull the mean toward the backdrop under the plates.
fn luma_pieces(pieces: &[PieceData]) -> impl Iterator<Item = &PieceData> {
    let usable = |p: &PieceData| p.rect.w >= 1.0 && p.rect.h >= 1.0;
    let inside = |p: &PieceData, q: &PieceData| {
        let (a, b) = (
            super::look::Snapped::of(p.rect),
            super::look::Snapped::of(q.rect),
        );
        a.left >= b.left
            && a.top >= b.top
            && a.left + a.w <= b.left + b.w
            && a.top + a.h <= b.top + b.h
    };
    pieces.iter().filter(move |p| {
        usable(p) && (p.flat || !pieces.iter().any(|q| q.flat && usable(q) && inside(p, q)))
    })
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

/// `monitor` cut to the strip a window along its top edge covers: the rows from the monitor's top to the window's bottom.
/// The source's valid rectangle (`dbb_win::backdrop::geometry::valid_rect`) is then that strip, and what lies below it
/// (the title bars and tab strips of maximised windows, which the blur would reach) is the repeated last row: it is
/// neither copied nor looked at by the pixel gate, so a change there does not wake the bar.
pub fn clamp_to_strip(monitor: MonitorInfo, window: Rect) -> MonitorInfo {
    let bottom = window
        .bottom
        .clamp(monitor.y, monitor.y.saturating_add(monitor.h as i32));
    MonitorInfo {
        h: (bottom - monitor.y) as u32,
        ..monitor
    }
}

/// One compositor frame of a display with `refresh_hz` (60 when it is not known, never slower than 30), plus 2 ms: how
/// long the DWM sprites and the overlay wait for each other at a hand-over (docs/shell-design.md 5.4).
pub fn frame_delay_for(refresh_hz: u32) -> Duration {
    let hz = if refresh_hz == 0 {
        60
    } else {
        refresh_hz.max(30)
    };
    Duration::from_micros(1_000_000 / u64::from(hz) + 2_000)
}

/// A window that is off the screen is paused like one under a fullscreen app (option B shows, the source is suspended).
fn paused(fullscreen: bool, hidden: bool) -> bool {
    fullscreen || hidden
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
    /// The monitor the running source was started for (as [`GlassWindow::source_monitor_for`] cut it).
    source_monitor: Option<MonitorInfo>,
    /// The window is a strip along the top of its monitor (the top bar): only the monitor's rows down to the window's
    /// bottom edge count as backdrop, below it the source repeats the strip's last row ([`clamp_to_strip`]).
    strip_only: bool,
    setting: bool,
    env_ok: bool,
    fullscreen: bool,
    /// The window is off the screen (a popup that is not shown: a menu level that is not open, a pinned popover under a
    /// fullscreen app). Counts like a fullscreen app: no source starts, a running one is suspended.
    hidden: bool,
    /// The window is a popup's: its source leaves every window of our process out of its backdrop (the bars, the other
    /// levels and popups, whenever they were made: nothing of ours is what a popup refracts), and it is ended on a
    /// thread of its own when it stops (the UI thread never waits for a hook thread to unhook).
    popup: bool,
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
    /// The DWM sprites are hidden (refraction has been on screen for a compositor frame).
    shown: bool,
    /// The first refraction frame was presented: the sprites go at this instant, one compositor frame later, so a frame
    /// that DWM composes late never shows neither of the two.
    hide_due: Option<Instant>,
    /// Back to option B: the sprites are visible again; the scene goes overlay-only at this instant, one compositor
    /// frame later, for the same reason.
    leave_due: Option<Instant>,
    /// The next look at the luma read in flight (the polls so far in `read_polls`).
    read_due: Option<Instant>,
    read_polls: u32,
    /// What the luma read in flight covers: the size and shape of each piece's rectangle.
    read_shapes: Vec<([u32; 2], Shape)>,
    /// The hand-over waits for the first luma, so the first refraction frame has the right scheme.
    first_waits: bool,
    /// A dock animation draws every compositor frame: a backdrop frame is only uploaded then, the animation's own frame
    /// presents it (or the deadline of [`Animating`] does).
    animating: Animating,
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
            strip_only: false,
            setting: false,
            env_ok: true,
            fullscreen: false,
            hidden: false,
            popup: false,
            region: None,
            grow: 0,
            pace: Throttle::new(FPS_CAP),
            luma_gate: Throttle::new(LUMA_FPS),
            scheme: SchemeState::new(1.0),
            fade_due: None,
            first: None,
            shown: false,
            hide_due: None,
            leave_due: None,
            read_due: None,
            read_polls: 0,
            read_shapes: Vec::new(),
            first_waits: false,
            animating: Animating::default(),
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

    /// What the mode machine is told for this window: the facts the app fed it, plus what the window knows itself
    /// (`has_glass`: a piece of glass; `paint_glass`: the look draws glass, not a tint; `has_render`: the GPU side exists).
    /// Nothing about how the window is used (a popup pinned or not) is in it.
    fn inputs(&self, has_glass: bool, paint_glass: bool, has_render: bool) -> Inputs {
        Inputs {
            setting: self.setting,
            has_glass,
            env_ok: self.env_ok && paint_glass,
            fullscreen: paused(self.fullscreen, self.hidden),
            ready: has_render && self.monitor.is_some(),
        }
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

    /// The first refraction frame was presented at `now`: the sprites are hidden one compositor frame later (once).
    /// Returns whether a deadline was made.
    pub(super) fn schedule_hide(&mut self, now: Instant, after: Duration) -> bool {
        if !self.machine.is_live() || self.shown || self.hide_due.is_some() {
            return false;
        }
        self.hide_due = Some(now + after);
        true
    }

    /// The hand-over waits for the first luma read: nothing is presented until it is done, or the first frame would
    /// show the scheme of before the backdrop was measured and then again with the right one.
    pub(super) fn blocks_present(&self) -> bool {
        self.first_waits
    }

    /// The first luma read is over (or given up): `true` when a hand-over waited for it and its first frame is due.
    fn release_first(&mut self) -> bool {
        std::mem::take(&mut self.first_waits)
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
        [
            self.pace.deadline(),
            self.machine.deadline(),
            self.fade_due,
            self.luma_gate.deadline(),
            self.hide_due,
            self.leave_due,
            self.read_due,
            self.animating.deadline(),
        ]
        .into_iter()
        .flatten()
        .min()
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

    /// A popup window went off the screen (`true`) or on it: its source is paused while it is off (a submenu that
    /// closed keeps its device and ring for the next time) and starts when it first shows. A bar is never hidden.
    pub(super) fn set_refraction_hidden(&mut self, hidden: bool) {
        if self.refraction.hidden != hidden {
            self.refraction.hidden = hidden;
            self.refraction_sync();
        }
    }

    /// The popup mirror stacks itself under the window again (the window was raised above windows that were shown since).
    pub(super) fn raise_source(&mut self) {
        if let Some(source) = self.refraction.source_mut() {
            source.glass_raised();
        }
    }

    /// The window is a popup's (made by `new_popup`): see [`Refraction::popup`]. Read when the source starts.
    pub(super) fn set_popup_source(&mut self) {
        self.refraction.popup = true;
    }

    /// A source exists, running or suspended: its session is what a pool keeps for the next popup.
    pub fn has_source(&self) -> bool {
        self.refraction.source.is_some()
    }

    /// The monitor the window is on, for the source. A running source for another monitor is started again.
    pub fn set_monitor(&mut self, monitor: Option<MonitorInfo>) {
        if self.refraction.monitor == monitor {
            return;
        }
        self.refraction.monitor = monitor;
        self.restart_for_monitor();
        self.refraction_sync();
    }

    /// The window is a strip along the top of its monitor (the top bar): the source takes the monitor cut to it
    /// ([`clamp_to_strip`]).
    pub fn set_strip_only(&mut self, on: bool) {
        if self.refraction.strip_only != on {
            self.refraction.strip_only = on;
            self.restart_for_monitor();
            self.refraction_sync();
        }
    }

    /// The monitor the source is made for: the window's, cut to the strip for a top bar.
    fn source_monitor_for(&self) -> Option<MonitorInfo> {
        let m = self.refraction.monitor?;
        Some(if self.refraction.strip_only {
            clamp_to_strip(m, self.rect)
        } else {
            m
        })
    }

    /// Makes a running source again when the monitor it was started for is not the one wanted now. Without a monitor
    /// there is nothing to start for: `refraction_sync` stops the source (`ready` goes false). With one, the source is
    /// made again for it: stopped without a failure, started at once when still wanted.
    fn restart_for_monitor(&mut self) {
        let wanted = self.source_monitor_for();
        if self.refraction.source.is_some()
            && self.refraction.source_monitor != wanted
            && wanted.is_some()
        {
            log::info!(
                "refraction {:#x}: the monitor changed, the source starts again",
                self.hwnd()
            );
            let now = Instant::now();
            let actions = self.refraction.machine.restart(now);
            self.run(actions, now);
        }
    }

    /// A dock animation draws a frame at every compositor frame while it runs (`on`): a backdrop frame that arrives
    /// then is only uploaded, and the animation's frame presents it. `false` when it ended.
    pub fn set_animating(&mut self, on: bool) {
        self.refraction.animating.set(on, Instant::now());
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
        if !self.poll_source_start(now) {
            return;
        }
        let Some(source) = self.refraction.source.as_ref() else {
            return;
        };
        if source.counters().is_closed() {
            log::warn!("refraction {:#x}: the capture closed (secure desktop or the mirror window went away)", self.hwnd());
            let actions = self.refraction.machine.fail(Failure::CaptureClosed);
            self.run(actions, now);
            return;
        }
        // The wake-up is the process's, not this window's: a window whose source has no frame waiting has nothing to do
        // (and must not start a frame-cap deadline for one).
        if !source.has_frame() {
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

    /// Adopts what the source's start worker made. `false` when the start failed (the source is stopped, option B stays).
    fn poll_source_start(&mut self, now: Instant) -> bool {
        let Some(source) = self.refraction.source.as_mut() else {
            return true;
        };
        let polled = source.poll_start();
        let again = source.is_starting();
        match polled {
            Some(Err(e)) => {
                log::warn!("refraction {:#x}: the source did not start: {e}; option B stays until the next trigger", self.hwnd());
                let actions = self.refraction.machine.fail(Failure::SourceError);
                self.run(actions, now);
                false
            }
            // The worker is done (another one may have followed it): the wait for a first frame runs from here.
            Some(Ok(())) => {
                if again {
                    self.refraction.machine.worker_started(now);
                } else {
                    self.refraction.machine.worker_done(now);
                }
                true
            }
            None => true,
        }
    }

    /// A start, a resume or a new region size made the source start a worker: the first-frame wait is for it.
    fn note_worker(&mut self, now: Instant) {
        if self
            .refraction
            .source
            .as_ref()
            .is_some_and(ThumbnailMirror::is_starting)
        {
            self.refraction.machine.worker_started(now);
        }
    }

    /// A deadline of [`backdrop_deadline`](Self::backdrop_deadline) passed.
    pub fn on_backdrop_deadline(&mut self) {
        let now = Instant::now();
        if !self.poll_source_start(now) {
            return;
        }
        let actions = self.refraction.machine.tick(now);
        if !actions.is_empty() {
            log::warn!(
                "refraction {:#x}: no frame from the source in time; option B stays",
                self.hwnd()
            );
            self.run(actions, now);
        }
        if self.refraction.pace.take_due(now) {
            self.take_and_draw(now);
        }
        // A frame uploaded during a dock animation whose next tick never came.
        if self.refraction.animating.take_due(now) && self.refraction.live() {
            self.draw_frame();
        }
        if self.refraction.fade_due.is_some_and(|d| now + SLACK >= d) {
            self.step_fade(now);
        }
        if self.refraction.luma_gate.take_due(now) {
            self.refraction.luma_gate.done(now);
            self.measure_scheme(now);
        }
        if self.refraction.read_due.is_some_and(|d| now + SLACK >= d) {
            self.poll_luma(now);
        }
        if self.refraction.hide_due.is_some_and(|d| now + SLACK >= d) {
            self.hide_sprites();
        }
        if self.refraction.leave_due.is_some_and(|d| now + SLACK >= d) {
            self.leave_overlay();
        }
    }

    // --- following the facts ----------------------------------------------------------------------------------------

    /// Brings the mode up to date with the setting, the environment, the GPU, the pieces and the window: starts, hands
    /// over, pauses or stops the source as `mode` says, and keeps the source's region on the window. Cheap when nothing
    /// changed (called at the start and the end of every `draw`).
    pub(super) fn refraction_sync(&mut self) {
        let now = Instant::now();
        let r = &self.refraction;
        let has_glass = has_glass(&self.content.pieces, self.keep.as_ref());
        let inputs = r.inputs(
            has_glass,
            self.look.paint == super::look::Paint::Glass,
            self.render.is_some(),
        );
        if inputs != r.machine.inputs() {
            let actions = self.refraction.machine.set_inputs(inputs, now);
            self.run(actions, now);
        }
        self.follow_region(now);
    }

    /// The growth of the region for the pieces now, and for the piece the window keeps its source for (`keep_glass`).
    fn grow_now(&self) -> u32 {
        grow_for(
            &self.look,
            self.content.pieces.iter().chain(self.keep.as_ref()),
            self.dpi,
        )
    }

    /// The region the source should deliver now, from the window and the pieces; `None` without a source.
    fn wanted_region(&self) -> Option<(Region, u32)> {
        if !self.refraction.machine.has_source() {
            return None;
        }
        let grow = self.grow_now();
        Some((region_of(self.rect, grow), grow))
    }

    /// Keeps the source's region on the window: a move retargets it, a new size makes refraction hand over again.
    fn follow_region(&mut self, now: Instant) {
        // A paused source (a fullscreen app, a dock slide) is not moved: it follows the window when it resumes.
        if matches!(self.refraction.machine.phase(), Phase::Paused) {
            return;
        }
        // A top bar that changed height: the strip the source treats as the backdrop changed with it.
        self.restart_for_monitor();
        let Some((region, grow)) = self.wanted_region() else {
            return;
        };
        let Some(old) = self.refraction.region else {
            return;
        };
        if old == region {
            return;
        }
        let resized = (old.w, old.h) != (region.w, region.h);
        self.refraction.region = Some(region);
        self.refraction.grow = grow;
        let Some(source) = self.refraction.source.as_mut() else {
            return;
        };
        if let Err(e) = source.set_region(region) {
            log::warn!(
                "refraction {:#x}: the source cannot follow the window: {e}",
                self.hwnd()
            );
            let actions = self.refraction.machine.fail(Failure::SourceError);
            self.run(actions, now);
            return;
        }
        if resized {
            let actions = self.refraction.machine.region_resized(now);
            self.run(actions, now);
            self.note_worker(now);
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
        self.refraction.hide_due = None;
        self.refraction.leave_due = None;
        self.refraction.read_due = None;
        self.refraction.read_shapes.clear();
        self.refraction.first_waits = false;
        self.sprites_stale = true;
    }

    /// Does what the mode machine says, in order.
    pub(super) fn run(&mut self, actions: Vec<Action>, now: Instant) {
        for action in actions {
            match action {
                Action::StartSource => self.start_source(now),
                Action::ResumeSource => self.resume_source(now),
                Action::HandOver => self.hand_over(now),
                Action::ShowDwm => self.show_dwm(now),
                Action::SuspendSource => {
                    if let Some(s) = self.refraction.source.as_mut() {
                        s.suspend();
                    }
                    self.refraction.pace.cancel();
                    self.refraction.first = None;
                    self.abandon_luma();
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
        let (Some(monitor), Some(render)) = (self.source_monitor_for(), self.render.as_ref())
        else {
            let actions = self.refraction.machine.fail(Failure::SourceError);
            self.run(actions, now);
            return;
        };
        let grow = self.grow_now();
        let region = region_of(self.rect, grow);
        let ctx = SourceContext {
            monitor,
            glass_hwnd: self.hwnd(),
            own_windows: self.hwnds().to_vec(),
            hide: HideMode::Cloak,
            wake: Wake::new(crate::msgs::post_backdrop),
            gpu: Some(render.gpu_handles()),
            // The capture keeps its default `MinUpdateInterval` (1 ms): any interval near the refresh period drops about
            // one frame in five (LB2, `dbb_win::backdrop::feed`), and one longer than it beats against the display
            // (1/60 s on a 120 or 144 Hz monitor delivered about 48 fps). The 60 fps pace is `pace` (`FrameCap`); the
            // frames the source delivers beyond it coalesce in its mailbox and share one wake-up.
            options: MirrorOptions {
                skip_own_process: self.refraction.popup,
                ..MirrorOptions::default()
            },
            tap: None,
        };
        let mut mirror = ThumbnailMirror::new();
        // Only the mirror window is made here; the tracker, the capture device, the ring and the session are made on a
        // worker, which wakes the app when it is done (`poll_source_start`). The first-frame deadline covers a worker
        // that never answers.
        let hwnd = self.hwnd();
        let started = crate::trace::timed_with(
            || format!("refraction {hwnd:#x}: source start (UI thread)"),
            || mirror.start_async(&ctx, region),
        );
        match started {
            Ok(()) => {
                log::info!(
                    "refraction {:#x}: source starting, region {}x{} (grow {grow})",
                    self.hwnd(),
                    region.w,
                    region.h
                );
                self.refraction.source = Some(mirror);
                self.refraction.source_monitor = Some(monitor);
                self.refraction.region = Some(region);
                self.refraction.grow = grow;
                self.refraction.stats.started += 1;
                self.refraction.scheme = SchemeState::new(self.app_look.scheme);
                self.note_worker(now);
            }
            Err(e) => {
                log::warn!("refraction {:#x}: the source did not start: {e}; option B stays until the next trigger", self.hwnd());
                let actions = self.refraction.machine.fail(Failure::SourceError);
                self.run(actions, now);
            }
        }
    }

    fn resume_source(&mut self, now: Instant) {
        // The window may have moved or changed size while the source was suspended (a fullscreen app, a dock slide): the
        // session starts for the region it has now, not for the old one and then again.
        let wanted = self.wanted_region();
        let Some(source) = self.refraction.source.as_mut() else {
            let actions = self.refraction.machine.fail(Failure::SourceError);
            self.run(actions, now);
            return;
        };
        if let Some((region, grow)) = wanted {
            if let Err(e) = source.set_region(region) {
                log::warn!(
                    "refraction {:#x}: the source cannot follow the window: {e}",
                    self.hwnd()
                );
            }
            self.refraction.region = Some(region);
            self.refraction.grow = grow;
        }
        let Some(source) = self.refraction.source.as_mut() else {
            return;
        };
        if let Err(e) = source.resume() {
            log::warn!(
                "refraction {:#x}: the source did not resume: {e}",
                self.hwnd()
            );
            let actions = self.refraction.machine.fail(Failure::SourceError);
            self.run(actions, now);
            return;
        }
        self.note_worker(now);
    }

    /// What the source counted, for the log when it ends. Which windows were behind the glass is not logged at info
    /// (class names and rectangles say what the user was doing): [`describe_windows`](Self::describe_windows) at debug.
    fn describe_source(&self) -> String {
        let Some(source) = self.refraction.source.as_ref() else {
            return String::new();
        };
        let c = source.counters();
        let o = std::sync::atomic::Ordering::Relaxed;
        let behind = source
            .tracker()
            .and_then(|t| t.last_list.lock().ok().map(|list| list.len()))
            .unwrap_or(0);
        format!(
            "os frames {}, published {}, clean {} (same pixels {}, {} unchecked), skipped {}, size mismatches {}; drawn {}, stale {}; {behind} windows behind",
            c.os_frames.load(o),
            c.published.load(o),
            c.clean.load(o),
            c.unchanged.load(o),
            c.recheck_skipped.load(o),
            c.skipped.load(o),
            c.size_mismatch.load(o),
            self.refraction.stats.drawn,
            self.refraction.stats.stale,
        )
    }

    /// The windows the source shows behind the glass (class, size, place): debug level only, for a developer who asks.
    fn describe_windows(&self) -> String {
        use dbb_win::backdrop::windows_set::class_name;
        self.refraction
            .source
            .as_ref()
            .and_then(ThumbnailMirror::tracker)
            .and_then(|t| {
                t.last_list.lock().ok().map(|list| {
                    list.iter()
                        .map(|w| {
                            format!(
                                "{:#x} {} {}x{} at {},{}",
                                w.hwnd,
                                class_name(w.hwnd),
                                w.rect.width(),
                                w.rect.height(),
                                w.rect.left,
                                w.rect.top
                            )
                        })
                        .collect::<Vec<_>>()
                        .join("; ")
                })
            })
            .unwrap_or_default()
    }

    /// Destroys the source: its windows, its threads, its sessions. The window is already option B (or never left it).
    pub(super) fn stop_source(&mut self) {
        if self.refraction.source.is_some() {
            log::info!(
                "refraction {:#x}: source stops: {}",
                self.hwnd(),
                self.describe_source()
            );
            if log::log_enabled!(log::Level::Debug) {
                log::debug!(
                    "refraction {:#x}: windows behind: [{}]",
                    self.hwnd(),
                    self.describe_windows()
                );
            }
        }
        if let Some(mut source) = self.refraction.source.take() {
            if self.refraction.popup {
                source.stop_in_background();
            } else {
                source.stop();
            }
            self.refraction.stats.stopped += 1;
        }
        self.refraction.source_monitor = None;
        self.refraction.region = None;
        self.refraction.first = None;
        self.refraction.pace.cancel();
        self.refraction.luma_gate.cancel();
        self.refraction.fade_due = None;
        self.abandon_luma();
        self.apply_scheme();
    }

    // --- frames -----------------------------------------------------------------------------------------------------

    /// Takes the newest frame of the source and draws it (or keeps it for the hand-over). A frame of another region than
    /// the current one is stale (the window moved after it was captured) and is dropped.
    fn take_and_draw(&mut self, now: Instant) {
        let Some(frame) = self
            .refraction
            .source
            .as_mut()
            .and_then(BackdropSource::take)
        else {
            return;
        };
        if self.refraction.region != Some(frame.region) {
            self.refraction.stats.stale += 1;
            self.drop_source_frame();
            return;
        }
        match self.refraction.machine.phase() {
            Phase::Starting { .. } => {
                self.refraction.first = Some(frame);
                let actions = self.refraction.machine.first_frame();
                self.run(actions, now);
            }
            Phase::Live => {
                // The luma read of an earlier frame, if one is in flight: looked at with every frame, never waited for.
                if self.refraction.read_due.is_some() {
                    self.poll_luma(now);
                }
                let uploaded = self.render.as_mut().is_some_and(|r| r.upload(frame));
                if !uploaded {
                    self.drop_source_frame();
                } else {
                    self.refraction.pace.done(now);
                    self.backdrop_new = true;
                    // A dock animation presents a frame at every compositor frame: this one rides on the next of them
                    // instead of presenting twice in one (`Animating` owes the draw at a deadline if that never comes).
                    // A hand-over still waiting for its first luma presents nothing (`draw_frame`): `finish_first` does.
                    if !self.refraction.animating.defers(now) {
                        self.draw_frame();
                    }
                    self.refraction.stats.drawn += 1;
                    self.note_backdrop_changed(now);
                }
            }
            Phase::Paused | Phase::Dwm => {}
        }
    }

    /// A frame the source published was not put on the glass: the source must not compare the next one with it.
    fn drop_source_frame(&mut self) {
        if let Some(source) = self.refraction.source.as_mut() {
            source.frame_dropped();
        }
    }

    /// One compositor frame of the monitor this window is on, plus a little: what the two modes' sprites wait for.
    pub(super) fn frame_delay(&self) -> Duration {
        frame_delay_for(self.refraction.monitor.map_or(0, |m| m.refresh_hz))
    }

    /// The first frame is here: full glass items over the new backdrop texture, then the first frame is drawn and
    /// presented. With an automatic scheme the first luma is read first (a few milliseconds, never waited for), so the
    /// frame has the right scheme at once. The sprites go one compositor frame after that frame ([`hide_sprites`]).
    fn hand_over(&mut self, now: Instant) {
        let Some(frame) = self.refraction.first.take() else {
            return;
        };
        let grow = self.refraction.grow;
        let Some(render) = self.render.as_mut() else {
            return;
        };
        render.enter_refraction(grow);
        if !render.upload(frame) {
            let actions = self.refraction.machine.fail(Failure::SourceError);
            self.run(actions, now);
            return;
        }
        self.refraction.shown = false;
        self.refraction.hide_due = None;
        self.refraction.leave_due = None;
        self.refraction.stats.hand_overs += 1;
        self.refraction.pace.done(now);
        self.refraction.luma_gate.done(now);
        self.backdrop_new = true;
        self.dirty = true;
        self.refraction.first_waits = self.start_measure(now);
        if !self.refraction.first_waits {
            self.present_first();
        }
    }

    /// Presents the first refraction frame.
    fn present_first(&mut self) {
        self.draw_frame();
        log::info!("refraction {:#x}: live", self.hwnd());
    }

    /// The first refraction frame is on screen: the DWM sprites go now (see `draw_frame`). They are left for one
    /// compositor frame so a frame DWM composes late still shows glass; for that frame both are visible.
    fn hide_sprites(&mut self) {
        self.refraction.hide_due = None;
        if !self.refraction.live() {
            return;
        }
        self.refraction.set_shown(true);
        self.sprites_stale = true;
        self.draw_frame();
    }

    /// Back to option B: the sprites show again, committed at once; the scene gets overlay-only glass, `AutoVsync`, one
    /// compositor frame later ([`leave_overlay`](Self::leave_overlay)). Until then the refraction frame stays under the
    /// returning sprites, the one frame where both are visible.
    fn show_dwm(&mut self, now: Instant) {
        self.refraction.shown = false;
        self.refraction.hide_due = None;
        self.refraction.fade_due = None;
        self.abandon_luma();
        // The scheme in use goes back to the app's: the content follows it.
        self.apply_scheme();
        self.sprites_stale = true;
        if !self.shown {
            // Off the screen (a popup that was hidden, or is being parked): nobody sees a frame in between, so there is
            // no compositor frame to wait for and nothing to present or commit.
            self.refraction.leave_due = None;
            self.leave_overlay();
            return;
        }
        self.commit_sprites();
        self.refraction.leave_due = Some(now + self.frame_delay());
        crate::msgs::post_backdrop();
    }

    /// The second half of [`show_dwm`](Self::show_dwm). A window that is off the screen only swaps its scene: what it
    /// owes is drawn when it is shown again.
    fn leave_overlay(&mut self) {
        self.refraction.leave_due = None;
        if let Some(render) = self.render.as_mut() {
            render.leave_refraction();
        }
        self.dirty = true;
        if self.shown {
            self.draw_frame();
        }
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

    /// Starts a luma measurement (at most `LUMA_FPS` times a second, by the callers).
    fn measure_scheme(&mut self, now: Instant) {
        self.start_measure(now);
    }

    /// Starts reading the backdrop under the pieces back: one copy of every piece's rectangle into one buffer, no wait.
    /// The result is collected by [`poll_luma`](Self::poll_luma) at the next look (a few milliseconds on, or the next
    /// frame). `false` when nothing was started (scheme not automatic, not live, a read in flight, no rectangles).
    fn start_measure(&mut self, now: Instant) -> bool {
        if !self.look.scheme_auto || !self.refraction.machine.is_live() {
            return false;
        }
        let Some(render) = self.render.as_mut() else {
            return false;
        };
        let grow = self.refraction.grow as i32;
        let (mut rects, mut shapes) = (Vec::new(), Vec::new());
        for p in luma_pieces(&self.content.pieces) {
            let s = super::look::Snapped::of(p.rect);
            if s.w < 1 || s.h < 1 {
                continue;
            }
            rects.push([s.left + grow, s.top + grow, s.w, s.h]);
            shapes.push((
                [s.w as u32, s.h as u32],
                Shape {
                    half_w: s.w as f32 / 2.0,
                    half_h: s.h as f32 / 2.0,
                    radius: p.radius,
                },
            ));
        }
        if !render.start_readback(&rects) {
            return false;
        }
        self.refraction.read_shapes = shapes;
        self.refraction.read_polls = 0;
        self.refraction.read_due = Some(now + READ_POLL);
        crate::msgs::post_backdrop();
        true
    }

    /// Looks at the luma read in flight, without blocking: done, it gives the scheme state the mean luma; not yet done,
    /// it is looked at again shortly (a bounded number of times); stale or failed, it is dropped. A hand-over that waited
    /// for it presents its first frame whatever came of it.
    fn poll_luma(&mut self, now: Instant) {
        self.refraction.read_due = None;
        let hwnd = self.hwnd();
        let Some(render) = self.render.as_mut() else {
            self.finish_first();
            return;
        };
        match render.poll_readback() {
            ReadState::Waiting => {
                self.refraction.read_polls += 1;
                if self.refraction.read_polls >= READ_POLLS_MAX {
                    log::debug!(
                        "refraction {hwnd:#x}: a luma read did not finish in time; dropped"
                    );
                    render.abandon_readback();
                    self.finish_first();
                } else {
                    self.refraction.read_due = Some(now + READ_POLL);
                    crate::msgs::post_backdrop();
                }
            }
            ReadState::Done(bgra) => {
                let shapes = std::mem::take(&mut self.refraction.read_shapes);
                let samples: Vec<(f32, f32)> = bgra
                    .iter()
                    .zip(&shapes)
                    .filter_map(|(px, (size, shape))| {
                        mean_luma(px, *size, *shape).map(|l| (l, (size[0] * size[1]) as f32))
                    })
                    .collect();
                if let Some(luma) = combine_luma(&samples) {
                    self.refraction.scheme.measure(luma);
                    if self.refraction.scheme.retarget(SchemeMode::Auto, now) {
                        self.refraction.fade_due = self
                            .refraction
                            .scheme
                            .animating()
                            .then_some(now + FADE_STEP);
                        self.apply_scheme();
                    }
                }
                self.finish_first();
            }
            ReadState::Idle => self.finish_first(),
        }
    }

    /// The hand-over was waiting for the first luma: its frame is presented now.
    fn finish_first(&mut self) {
        if self.refraction.release_first() {
            self.present_first();
        }
    }

    /// Gives up the luma read in flight (the source stops, the window is suspended or leaves refraction). A hand-over
    /// that waited for it never happens.
    fn abandon_luma(&mut self) {
        self.refraction.read_due = None;
        self.refraction.read_shapes.clear();
        self.refraction.first_waits = false;
        if let Some(render) = self.render.as_mut() {
            render.abandon_readback();
        }
    }

    /// One step of a scheme cross-fade.
    fn step_fade(&mut self, now: Instant) {
        self.refraction.scheme.advance(now);
        self.refraction.fade_due = self
            .refraction
            .scheme
            .animating()
            .then_some(now + FADE_STEP);
        self.apply_scheme();
        // A step that moved the look is followed by the owner's repaint (`take_look_changed`), which draws the frame: this
        // one would be a second present for the same step. A step that moved nothing has nothing to draw either way.
        if !self.refraction.look_changed {
            self.draw_frame();
        }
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
        PieceData {
            rect: RectF {
                x: 10.0,
                y: 9.0,
                w,
                h,
            },
            radius: h * 0.34,
            bounds,
            flat: false,
            reads_backdrop: false,
        }
    }

    fn dock_bounds(w: f32, h: f32) -> RectF {
        RectF {
            x: 0.0,
            y: 9.0,
            w,
            h,
        }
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
        assert_eq!(
            t.deadline(),
            None,
            "the timer exists only while a frame waits"
        );
        // A wake-up long after: drawn at once.
        assert_eq!(t.request(at(1000, t0)), Go::Now);
    }

    #[test]
    fn a_timer_that_fires_a_hair_early_is_still_due() {
        let t0 = Instant::now();
        let mut t = Throttle::new(FPS_CAP);
        t.done(t0);
        let Go::Later(d) = t.request(at(1, t0)) else {
            panic!("waits")
        };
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
        let Go::Later(d) = t.request(at(2, t0)) else {
            panic!("waits")
        };
        assert!(!t.take_due(at(5, t0)), "not due yet: it keeps waiting");
        assert_eq!(t.deadline(), Some(d));
        assert!(t.take_due(d), "due");
        assert_eq!(
            t.deadline(),
            None,
            "taken even if the frame turns out to be gone: the timer is not re-armed in the past"
        );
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
        let mut r = Refraction {
            fade_due: Some(t0 + Duration::from_millis(30)),
            ..Refraction::default()
        };
        assert_eq!(r.deadline(), Some(t0 + Duration::from_millis(30)));
        r.pace.done(t0);
        let Go::Later(d) = r.pace.request(t0 + Duration::from_millis(2)) else {
            panic!("waits")
        };
        assert_eq!(
            r.deadline(),
            Some(d),
            "the frame cap is sooner than the fade"
        );
        r.pace.cancel();
        r.fade_due = None;
        assert_eq!(r.deadline(), None);
    }

    #[test]
    fn a_start_that_waits_for_its_first_frame_owes_a_deadline() {
        let t0 = Instant::now();
        let mut r = Refraction::default();
        let on = Inputs {
            setting: true,
            has_glass: true,
            env_ok: true,
            fullscreen: false,
            ready: true,
        };
        assert_eq!(r.machine.set_inputs(on, t0), vec![Action::StartSource]);
        assert_eq!(
            r.deadline(),
            Some(t0 + super::super::mode::FIRST_FRAME_DEADLINE)
        );
        r.machine.first_frame();
        assert_eq!(
            r.deadline(),
            None,
            "a live window with nothing changing behind it sleeps: 0 frames, 0 wake-ups"
        );
    }

    #[test]
    fn every_deadline_the_window_waits_for_is_one_the_timer_is_armed_for() {
        let t0 = Instant::now();
        let mut r = Refraction::default();
        let ms = |n| t0 + Duration::from_millis(n);
        r.hide_due = Some(ms(30));
        assert_eq!(r.deadline(), Some(ms(30)));
        r.leave_due = Some(ms(20));
        assert_eq!(r.deadline(), Some(ms(20)));
        r.read_due = Some(ms(5));
        assert_eq!(
            r.deadline(),
            Some(ms(5)),
            "the luma read is looked at first"
        );
        r.read_due = None;
        r.leave_due = None;
        r.hide_due = None;
        assert_eq!(r.deadline(), None, "nothing waits: the thread sleeps");
    }

    #[test]
    fn the_sprites_are_hidden_once_one_compositor_frame_after_the_first_refraction_frame() {
        let t0 = Instant::now();
        let mut r = Refraction::default();
        let frame = frame_delay_for(120);
        assert!(!r.schedule_hide(t0, frame), "option B: nothing to hide");
        let on = Inputs {
            setting: true,
            has_glass: true,
            env_ok: true,
            fullscreen: false,
            ready: true,
        };
        r.machine.set_inputs(on, t0);
        assert!(
            !r.schedule_hide(t0, frame),
            "starting: option B still shows"
        );
        r.machine.first_frame();
        assert!(r.schedule_hide(t0, frame));
        assert_eq!(r.deadline(), Some(t0 + frame));
        assert!(
            !r.hides_sprites(),
            "not before the deadline: the sprites stay for the frame"
        );
        assert!(
            !r.schedule_hide(t0 + Duration::from_millis(3), frame),
            "once"
        );
        assert_eq!(
            r.deadline(),
            Some(t0 + frame),
            "the later frames do not push it back"
        );
        r.hide_due = None;
        r.set_shown(true);
        assert!(r.hides_sprites());
        assert!(!r.schedule_hide(t0, frame), "already hidden");
    }

    #[test]
    fn the_wait_for_the_sprites_is_one_compositor_frame_of_the_display() {
        assert_eq!(frame_delay_for(60), Duration::from_micros(16_666 + 2_000));
        assert_eq!(frame_delay_for(240), Duration::from_micros(4_166 + 2_000));
        assert_eq!(frame_delay_for(0), frame_delay_for(60), "unknown: 60 Hz");
        assert_eq!(
            frame_delay_for(10),
            frame_delay_for(30),
            "never longer than a 30 Hz frame"
        );
    }

    // dock animation and backdrop frames

    #[test]
    fn a_frame_uploaded_during_an_animation_is_drawn_at_the_grace_deadline_if_no_tick_comes() {
        let t0 = Instant::now();
        let mut a = Animating::default();
        assert!(!a.defers(t0), "no animation: draw now");
        assert_eq!(a.deadline(), None);
        a.set(true, t0);
        assert!(a.defers(at(5, t0)), "rides on the animation's next frame");
        let due = t0 + ANIMATION_FRAME_GRACE;
        assert_eq!(
            a.deadline(),
            Some(due),
            "the draw is owed when the grace ends: the timer is armed for it"
        );
        // The animator was cancelled outside a frame: no tick, no `set` again.
        assert!(!a.take_due(at(20, t0)), "not due yet");
        assert!(a.take_due(due), "due: draw the waiting frame");
        assert_eq!(a.deadline(), None, "once");
        assert!(!a.take_due(due + Duration::from_secs(1)));
    }

    #[test]
    fn a_running_animation_keeps_the_owed_draw_back_and_its_end_leaves_it_owed() {
        let t0 = Instant::now();
        let mut a = Animating::default();
        a.set(true, t0);
        assert!(a.defers(at(10, t0)));
        // The animation ticks again before the deadline: the grace moves on, the draw with it.
        a.set(true, at(40, t0));
        assert!(
            !a.take_due(t0 + ANIMATION_FRAME_GRACE),
            "the animation still runs: its tick presents"
        );
        assert_eq!(a.deadline(), Some(at(40, t0) + ANIMATION_FRAME_GRACE));
        // The animation ends: what it did not present is still owed.
        a.set(false, at(60, t0));
        assert!(a.deadline().is_some());
        assert!(a.take_due(at(40, t0) + ANIMATION_FRAME_GRACE));
        assert!(
            !a.defers(at(200, t0)),
            "after the end a frame is drawn at once"
        );
    }

    #[test]
    fn a_draw_owed_to_an_animation_arms_the_window_timer() {
        let t0 = Instant::now();
        let mut r = Refraction::default();
        r.animating.set(true, t0);
        assert!(r.animating.defers(t0));
        assert_eq!(r.deadline(), Some(t0 + ANIMATION_FRAME_GRACE));
        assert!(r.animating.take_due(t0 + ANIMATION_FRAME_GRACE));
        assert_eq!(r.deadline(), None, "spent: the thread sleeps again");
    }

    #[test]
    fn nothing_is_presented_while_the_hand_over_waits_for_its_first_luma() {
        let mut r = Refraction::default();
        assert!(!r.blocks_present());
        r.first_waits = true;
        assert!(
            r.blocks_present(),
            "a draw before the luma would show the old scheme, then again"
        );
        assert!(
            r.release_first(),
            "the luma is done: the first frame is presented now"
        );
        assert!(!r.blocks_present());
        assert!(!r.release_first(), "once: no second 'live'");
    }

    // pinning

    #[test]
    fn a_pinned_blur_is_the_same_for_every_size_of_an_animated_glass() {
        let look = Look::default();
        let big = piece(520.0, 60.0, Some(dock_bounds(520.0, 60.0)));
        let (sigma, dec) = pinned_blur(&look, [520.0, 60.0], big.radius, 96);
        // The glass at rest is narrower; its height is the same, but also try a glass whose height changes.
        for (w, h) in [
            (300.0, 60.0),
            (410.0, 60.0),
            (520.0, 60.0),
            (480.0, 52.0),
            (500.0, 44.0),
        ] {
            let p = piece(w, h, big.bounds);
            let g = piece_params(&look, &p, 96, 40).expect("fits");
            let r = g.resolve();
            assert!(
                (r.sigma_px - sigma).abs() < 1e-3,
                "{w}x{h}: sigma {} vs {sigma}",
                r.sigma_px
            );
            assert_eq!(r.decimation, dec, "{w}x{h}");
        }
    }

    #[test]
    fn without_pinning_the_blur_follows_the_size_which_is_what_pinning_prevents() {
        let look = Look::default();
        let a = base_params(&look, [300.0, 60.0], 20.0, 96)
            .resolve()
            .sigma_px;
        let b = base_params(&look, [300.0, 44.0], 20.0, 96)
            .resolve()
            .sigma_px;
        assert!(
            (a - b).abs() > 0.01,
            "the resolved sigma follows the height: {a} vs {b}"
        );
    }

    #[test]
    fn a_piece_with_bounds_reserves_the_draw_size_of_its_bounds() {
        let look = Look::default();
        let p = piece(300.0, 60.0, Some(dock_bounds(520.0, 60.0)));
        let res = reserve_of(&look, &p, 96, 40).expect("bounds give a reserve");
        let at_bounds = piece_params(&look, &piece(520.0, 60.0, p.bounds), 96, 40)
            .unwrap()
            .resolve()
            .draw_size;
        assert_eq!(res, at_bounds);
        assert!(res[0] >= 520, "{res:?}");
        assert_eq!(
            reserve_of(&look, &piece(300.0, 60.0, None), 96, 40),
            None,
            "no bounds, no reserve"
        );
    }

    #[test]
    fn the_region_reaches_far_enough_for_the_largest_glass_and_its_blur() {
        let look = Look::default();
        let p = piece(300.0, 60.0, Some(dock_bounds(520.0, 60.0)));
        let reach = reach_px(&look, std::slice::from_ref(&p), 96);
        let g = piece_params(&look, &piece(520.0, 60.0, p.bounds), 96, 40)
            .unwrap()
            .resolve();
        assert_eq!(reach, g.margin + g.blur_reach_px());
        let grow = grow_for(&look, std::slice::from_ref(&p), 96);
        assert!(
            grow >= reach && grow.is_multiple_of(GROW_STEP) && grow < reach + GROW_STEP,
            "grow {grow}, reach {reach}"
        );
        // Frosted glass blurs farther.
        let frosted = Look {
            appearance: 1.0,
            ..look
        };
        assert!(reach_px(&frosted, std::slice::from_ref(&p), 96) > reach);
        assert_eq!(grow_for(&look, &[], 96), 0, "no glass, no region");
    }

    #[test]
    fn the_region_is_the_window_grown_on_every_side() {
        let w = Rect {
            left: 100,
            top: 1300,
            right: 900,
            bottom: 1440,
        };
        let r = region_of(w, 24);
        assert_eq!((r.x, r.y, r.w, r.h), (76, 1276, 848, 188));
        assert_eq!(
            (r.right(), r.bottom()),
            (924, 1464),
            "it may reach past the monitor: the source repeats the edge"
        );
    }

    #[test]
    fn a_top_bar_takes_the_monitor_cut_to_its_strip_so_the_windows_below_are_not_backdrop() {
        let monitor = MonitorInfo {
            handle: 1,
            x: 2560,
            y: 0,
            w: 2560,
            h: 1440,
            refresh_hz: 144,
        };
        let bar = Rect {
            left: 2560,
            top: 0,
            right: 5120,
            bottom: 37,
        };
        let cut = clamp_to_strip(monitor, bar);
        assert_eq!((cut.x, cut.y, cut.w, cut.h), (2560, 0, 2560, 37));
        assert_eq!(
            (cut.handle, cut.refresh_hz),
            (1, 144),
            "only the rectangle changes"
        );
        // The region reaches `grow` px below the bar; the valid part stops at the strip, the rest repeats its last row.
        let region = region_of(bar, 56);
        assert_eq!(
            dbb_win::backdrop::geometry::valid_rect(region, &cut),
            Some((56, 56, 2616, 93))
        );
        assert_eq!(region.h, 37 + 112);
        // A bar taller than the monitor, or above it, never gives a negative or oversized height.
        assert_eq!(
            clamp_to_strip(
                monitor,
                Rect {
                    bottom: 9999,
                    ..bar
                }
            )
            .h,
            1440
        );
        assert_eq!(clamp_to_strip(monitor, Rect { bottom: -5, ..bar }).h, 0);
    }

    // popups

    #[test]
    fn a_popup_is_paused_while_it_is_off_the_screen_or_a_fullscreen_app_covers_its_monitor() {
        assert!(!paused(false, false));
        assert!(paused(true, false), "a fullscreen app");
        assert!(paused(false, true), "a popup that is not shown");
        assert!(
            paused(true, true),
            "both: it resumes only when both are over"
        );
    }

    /// A popup window that a host fed, as `popup::feed` does, on a monitor with refraction on.
    fn fed_popup() -> Refraction {
        let monitor = MonitorInfo {
            handle: 1,
            x: 0,
            y: 0,
            w: 2560,
            h: 1440,
            refresh_hz: 144,
        };
        Refraction {
            setting: true,
            env_ok: true,
            monitor: Some(monitor),
            popup: true,
            ..Refraction::default()
        }
    }

    #[test]
    fn pinning_a_popup_changes_no_input_and_keeps_its_source() {
        let t0 = Instant::now();
        let mut r = fed_popup();
        // Shown (the host cleared `hidden`), with its glass and its GPU side: the source starts and goes live.
        r.hidden = false;
        let inputs = r.inputs(true, true, true);
        assert!(inputs.wanted() && !inputs.fullscreen);
        assert_eq!(r.machine.set_inputs(inputs, t0), vec![Action::StartSource]);
        r.machine.first_frame();
        // Pinning changes the host's mode and nothing the window is fed (`Host::pin` calls no setter that reaches here):
        // the inputs are what they were, and the machine has nothing to do.
        assert_eq!(r.inputs(true, true, true), r.machine.inputs());
        assert_eq!(r.machine.set_inputs(r.inputs(true, true, true), t0), vec![]);
        assert!(r.live());
        assert_eq!(
            r.deadline(),
            None,
            "a pinned popover over a still backdrop owes nothing: 0 wake-ups"
        );
        // What does change them: the window going off the screen, which pauses (not stops) the source.
        r.hidden = true;
        assert_eq!(
            r.machine.set_inputs(r.inputs(true, true, true), t0),
            vec![Action::ShowDwm, Action::SuspendSource]
        );
        assert!(r.machine.has_source());
    }

    #[test]
    fn a_window_that_never_asked_is_not_hidden_and_is_not_a_popup() {
        let r = Refraction::default();
        assert!(
            !r.hidden && !r.popup,
            "a bar is never hidden, and keeps the list of windows its owner names"
        );
    }

    fn flat_piece(w: f32, h: f32) -> PieceData {
        PieceData {
            rect: RectF {
                x: 0.0,
                y: 0.0,
                w,
                h,
            },
            radius: 0.0,
            bounds: None,
            flat: true,
            reads_backdrop: true,
        }
    }

    #[test]
    fn a_plate_inside_the_strip_is_not_measured_twice() {
        let strip = flat_piece(1920.0, 37.0);
        let inside = piece(100.0, 28.0, None);
        let sticking_out = PieceData {
            rect: RectF {
                x: 1880.0,
                y: 9.0,
                w: 100.0,
                h: 28.0,
            },
            ..inside
        };
        // The plate lies in the strip: only the strip is read. One that sticks out of it is its own area.
        assert_eq!(luma_pieces(&[strip, inside]).count(), 1);
        assert!(luma_pieces(&[strip, inside]).next().unwrap().flat);
        assert_eq!(luma_pieces(&[strip, inside, sticking_out]).count(), 2);
        // Without a strip every plate counts; an empty piece never does.
        assert_eq!(luma_pieces(&[inside, sticking_out]).count(), 2);
        assert_eq!(luma_pieces(&[strip, piece(0.0, 28.0, None)]).count(), 1);
    }

    #[test]
    fn a_kept_piece_holds_the_source_while_the_only_plate_is_away_and_the_region_does_not_change_when_it_comes_back(
    ) {
        let t0 = Instant::now();
        let plate = piece(120.0, 29.0, None);
        let kept = PieceData {
            rect: RectF {
                x: 0.0,
                y: 0.0,
                w: 116.0,
                h: 29.0,
            },
            ..plate
        };
        assert!(has_glass(&[plate], None));
        assert!(
            !has_glass(&[], None),
            "nothing kept, nothing drawn: no glass, the source stops"
        );
        assert!(
            has_glass(&[], Some(&kept)),
            "nothing drawn, one kept: the source stays"
        );
        assert!(!has_glass(&[piece(0.0, 29.0, None)], None));
        // The mode machine: the plate goes (the app plate with no window in front) and comes back.
        let mut r = Refraction {
            setting: true,
            env_ok: true,
            monitor: Some(MonitorInfo {
                handle: 1,
                x: 0,
                y: 0,
                w: 1920,
                h: 1080,
                refresh_hz: 60,
            }),
            ..Refraction::default()
        };
        assert_eq!(
            r.machine
                .set_inputs(r.inputs(has_glass(&[plate], Some(&kept)), true, true), t0),
            vec![Action::StartSource]
        );
        r.machine.first_frame();
        assert_eq!(
            r.machine
                .set_inputs(r.inputs(has_glass(&[], Some(&kept)), true, true), t0),
            vec![],
            "the plate went: nothing happens"
        );
        assert!(r.live());
        // The region follows the toggles, not the plate that is shown.
        let look = Look::default();
        assert_eq!(
            grow_for(&look, [&plate, &kept], 96),
            grow_for(&look, [&kept], 96)
        );
        assert_eq!(grow_for(&look, [&kept], 96), grow_for(&look, [&plate], 96));
        // Without it the source would have stopped.
        let mut r = Refraction {
            setting: true,
            env_ok: true,
            monitor: r.monitor,
            ..Refraction::default()
        };
        r.machine.set_inputs(r.inputs(true, true, true), t0);
        r.machine.first_frame();
        assert_eq!(
            r.machine
                .set_inputs(r.inputs(has_glass(&[], None), true, true), t0),
            vec![Action::ShowDwm, Action::StopSource]
        );
    }

    #[test]
    fn the_region_for_a_kept_plate_is_that_of_every_plate_the_bar_can_have() {
        use crate::top_bar::compose::plate_reserve;
        let look = Look::default();
        for dpi in [96u32, 144, 192] {
            let r = plate_reserve(crate::bar::scale(37, dpi), dpi);
            let of_width = |w: f32| PieceData {
                rect: RectF {
                    x: 8.0,
                    y: r.rect.top as f32,
                    w,
                    h: r.rect.height() as f32,
                },
                radius: r.radius as f32,
                ..piece(1.0, 1.0, None)
            };
            let kept = of_width(r.rect.width() as f32);
            let kept_grow = grow_for(&look, [&kept], dpi);
            assert!(
                kept_grow > 0,
                "dpi {dpi}: a bar with plates on has a region even with none showing"
            );
            // A plate of any width the bar makes (a glyph's, the app name with its title) asks for no more.
            for w in [r.rect.height() as f32, 60.0, 120.0, 400.0, 1200.0] {
                assert!(
                    grow_for(&look, [&of_width(w)], dpi) <= kept_grow,
                    "dpi {dpi}, width {w}"
                );
            }
        }
    }

    #[test]
    fn luma_of_several_pieces_is_weighted_by_area() {
        assert_eq!(combine_luma(&[]), None);
        assert_eq!(combine_luma(&[(0.2, 0.0)]), None);
        let l = combine_luma(&[(1.0, 300.0), (0.0, 100.0)]).unwrap();
        assert!((l - 0.75).abs() < 1e-6, "{l}");
    }
}

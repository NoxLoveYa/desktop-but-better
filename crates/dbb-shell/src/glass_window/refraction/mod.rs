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

use dbb_glass::{GlassParams, SchemeState, Shape};
use dbb_win::{
    backdrop::{BackdropFrame, BackdropSource, Region, ThumbnailMirror},
    monitor::MonitorInfo,
};

use super::{
    content::PieceData,
    look::{flat_glass_params, glass_params, Look},
    mode::{Action, Failure, Inputs, Machine},
    GlassWindow,
};

mod control;
mod frames;
mod geometry;
mod hold;
mod scheme;
mod source;
mod throttle;

use geometry::{frame_delay_for, has_glass, paused, pin_size, pinned_blur};
use hold::{Parked, Smaller};
pub use source::rearm_removal_log;
use throttle::{Animating, Throttle};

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

// --- the state of one window ---------------------------------------------------------------------------------------------

/// What happened, for the log and the tests.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stats {
    /// Sources made (`StartSource`).
    pub started: u64,
    /// Sources destroyed (`StopSource`, or a parked one whose minute ended).
    pub stopped: u64,
    /// Capture sessions made: a new source, or a new size of the region.
    pub sessions: u64,
    /// Sources parked when `glass.mode` left refraction.
    pub parked: u64,
    /// Parked sources that resumed instead of a new one.
    pub reused: u64,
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
    /// levels and popups, whenever they were made: nothing of ours is what a popup refracts).
    popup: bool,
    /// What the source delivers now (and the glass's texture must be as big as).
    region: Option<Region>,
    /// The region's growth beyond the window: the running session's, which is never less than the glass needs
    /// ([`hold::choose_grow`]).
    grow: u32,
    /// The need is far below `grow` and has been for a while: the session shrinks at its deadline.
    smaller: Option<Smaller>,
    /// A bar's suspended source, kept for a minute after `glass.mode` left refraction ([`hold`]).
    parked: Option<Parked>,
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
    /// [`GlassWindow::hold_scheme`]: after the first luma read of a live period no other is made.
    scheme_held: bool,
    /// A luma read has completed since the window went live (cleared when it leaves live).
    measured_since_live: bool,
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
            smaller: None,
            parked: None,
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
            scheme_held: false,
            measured_since_live: false,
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

    #[cfg(test)]
    pub fn stats(&self) -> Stats {
        self.stats
    }

    #[cfg(test)]
    pub fn phase(&self) -> super::mode::Phase {
        self.machine.phase()
    }

    /// The running source, if any.
    pub(super) fn source_mut(&mut self) -> Option<&mut ThumbnailMirror> {
        self.source.as_mut()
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

    /// When the session may shrink; `None` unless a running source is waiting for it (a paused one is not looked at, so
    /// its deadline would be past for ever).
    fn shrink_deadline(&self) -> Option<Instant> {
        let looked_at = self.source.is_some()
            && self.region.is_some()
            && !matches!(self.machine.phase(), super::mode::Phase::Paused);
        self.smaller.filter(|_| looked_at).map(|s| s.due_at())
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
            self.shrink_deadline(),
            self.parked.as_ref().map(Parked::deadline),
        ]
        .into_iter()
        .flatten()
        .min()
    }
}

// --- tests --------------------------------------------------------------------------------------------------------------

// --- what the rest of `glass_window` calls ---------------------------------------------------------------------------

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

impl GlassWindow {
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

    /// Brings the mode up to date with the setting, the environment, the GPU, the pieces and the window: starts, hands
    /// over, pauses or stops the source as `mode` says, and keeps the source's region on the window. Cheap when nothing
    /// changed (called at the start and the end of every `draw`).
    pub(super) fn refraction_sync(&mut self) {
        let now = Instant::now();
        let r = &self.refraction;
        let has_glass = has_glass(&self.content.pieces, self.keep.as_ref());
        let inputs = r.inputs(
            has_glass,
            self.look.paint == crate::glass_window::look::Paint::Glass,
            self.render.is_some(),
        );
        if inputs != r.machine.inputs() {
            let actions = self.refraction.machine.set_inputs(inputs, now);
            self.run(actions, now);
        }
        self.follow_region(now);
    }

    /// One compositor frame of the monitor this window is on, plus a little: what the two modes' sprites wait for.
    pub(super) fn frame_delay(&self) -> Duration {
        frame_delay_for(self.refraction.monitor.map_or(0, |m| m.refresh_hz))
    }

    /// A source exists or is parked: either holds the GPU device it was started with.
    pub(super) fn holds_gpu_source(&self) -> bool {
        self.refraction.source.is_some() || self.refraction.parked.is_some()
    }

    /// The GPU device went away (or the render was lost): the source's textures live on it, so refraction ends here. The
    /// render is rebuilt in option B right after, which makes the `ShowDwm` of the machine's answer unnecessary: only the
    /// source is stopped. The failure is not latched past the next retry trigger (`refresh` is one).
    pub(super) fn refraction_device_gone(&mut self) {
        let actions = self.refraction.machine.fail(Failure::SourceError);
        if actions.contains(&Action::StopSource) {
            self.stop_source();
        }
        // A parked source lives on the lost device too.
        self.release_parked();
        self.refraction.shown = false;
        self.refraction.hide_due = None;
        self.refraction.leave_due = None;
        self.refraction.read_due = None;
        self.refraction.read_shapes.clear();
        self.refraction.first_waits = false;
        self.refraction.left_live();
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
                Action::StopSource => self.stop_or_park(now),
            }
        }
        // A start (or a resume, or a new hand-over) owes a first frame within two seconds: the app arms its one deadline
        // timer when it hears of it. Actions also come out of `draw`, which the app does not follow with a timer check.
        if self.refraction.machine.deadline().is_some() {
            crate::msgs::post_backdrop();
        }
    }

    /// Destroys the source: its windows, its threads, its sessions. The window is already option B (or never left it).
    pub(super) fn stop_source(&mut self) {
        self.release_parked();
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
            // Never on the UI thread: the capture session and the tracker's hook thread end on a thread of their own
            // (a bar's synchronous stop took 0.45 to 1.4 s at a monitor change and froze every animation). The exit
            // joins the thread (`join_source_stops`).
            super::stop_threads::track(source.stop_in_background());
            self.refraction.stats.stopped += 1;
        }
        self.forget_source_state();
    }

    /// What the window held for a source that is gone (ended or parked).
    pub(super) fn forget_source_state(&mut self) {
        self.refraction.source_monitor = None;
        self.refraction.region = None;
        self.refraction.smaller = None;
        self.refraction.first = None;
        self.refraction.pace.cancel();
        self.refraction.luma_gate.cancel();
        self.refraction.fade_due = None;
        self.abandon_luma();
        self.apply_scheme();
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

#[cfg(test)]
mod tests;

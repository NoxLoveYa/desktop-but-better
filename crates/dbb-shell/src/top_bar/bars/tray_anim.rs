//! The tray rows of the bars in motion: one tween of the animator per bar, frames from a frame clock of the top bars, and
//! what a frame, the "Animation effects" setting and a bar's layout do to them (docs/visual-design.md 4).
//!
//! The same pieces as the dock's: `crate::anim::Animator` holds the clock exactly while a bar's run is on, so frames are
//! posted ([`WM_APP_TRAY_FRAME`](super::WM_APP_TRAY_FRAME)) only while something moves and nothing wakes at rest; the shape
//! of the motion is [`Motion`] (pure). Each bar has its own run, so a change on one monitor moves that bar only.

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use dbb_config::{FpsRatio, Settings};
use dbb_win::frame_clock::{Frame, FrameClock, FrameClockOptions};
use dbb_win::tray::table::IconKey;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};

use super::present::present;
use super::{BarState, TopBars, WM_APP_TRAY_FRAME};
use crate::anim::{Anim, AnimId, Animator, ClockControl, Curve};
use crate::bar::window::BarWindow;
use crate::msgs;
use crate::top_bar::tray_motion::{Drawn, Layout, Motion, Retarget};
use crate::top_bar::tray_row::MAX_INLINE;
use crate::tray::model::Image;
use crate::tray::IconView;

/// The one animation of a bar: its run, 0 to 1.
const RUN: AnimId = AnimId(0x5452_4159_5255_4e31);

/// The frame clock of the top bars, or nothing when it could not be made (the rows then change without motion). One for all
/// bars: every bar's animator holds it while its run is on (the clock counts the holds).
#[derive(Clone)]
pub(crate) struct TrayClock(Option<Rc<FrameClock>>);

impl TrayClock {
    /// Starts the (parked) clock thread; it posts [`WM_APP_TRAY_FRAME`] to the app window.
    fn make(app: isize) -> Self {
        match FrameClock::new(
            HWND(app as *mut _),
            WM_APP_TRAY_FRAME,
            FrameClockOptions::default(),
        ) {
            Ok(c) => Self(Some(Rc::new(c))),
            Err(e) => {
                log::warn!("top bar frame clock: {e}; the tray row changes without motion");
                Self(None)
            }
        }
    }

    pub(super) fn is_live(&self) -> bool {
        self.0.is_some()
    }

    /// A clock that posts nothing (tests of what a running bar answers).
    #[cfg(test)]
    pub(super) fn dark() -> Self {
        Self(None)
    }
}

impl ClockControl for TrayClock {
    fn acquire(&self) {
        if let Some(c) = &self.0 {
            c.acquire();
        }
    }
    fn release(&self) {
        if let Some(c) = &self.0 {
            c.release();
        }
    }
    fn ack(&self, lparam: LPARAM) -> bool {
        self.0.as_ref().is_none_or(|c| c.ack(lparam))
    }
}

/// What a frame did to a bar's run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Tick {
    /// No run: the bar is at rest.
    Idle,
    /// The run moved on.
    Moving,
    /// The run ended with this frame.
    Done,
}

/// The motion of one bar's tray row: its shape ([`Motion`]) and the animator that times it.
pub(super) struct BarMotion<C: ClockControl = TrayClock> {
    row: Motion,
    /// `None` until the bar is laid out with a clock: no motion.
    animator: Option<Animator<C>>,
    /// The pictures of the icons that are in the row or on their way out of it, for the ones that left the list.
    pictures: HashMap<IconKey, Arc<Image>>,
}

impl<C: ClockControl> Default for BarMotion<C> {
    fn default() -> Self {
        Self {
            row: Motion::default(),
            animator: None,
            pictures: HashMap::new(),
        }
    }
}

impl<C: ClockControl> BarMotion<C> {
    /// The bar takes the clock (once) and says whether it moves: `on` is "Animation effects" and a clock that runs. Returns
    /// `true` when a run ended because of it (the bar is drawn again).
    pub(super) fn attach(&mut self, clock: C, on: bool) -> bool {
        self.animator.get_or_insert_with(|| Animator::new(clock));
        self.set_enabled(on)
    }

    /// `motion.speed`: the runs started from now on play `k` times as fast (`Animator::set_speed`).
    pub(super) fn set_speed(&mut self, k: f32) {
        if let Some(a) = &mut self.animator {
            a.set_speed(k);
        }
    }

    /// Motion on or off. Off ends a run at once (the row is drawn as it ends); `true` when one ended.
    pub(super) fn set_enabled(&mut self, on: bool) -> bool {
        let ended = self.animator.as_mut().is_some_and(|a| a.set_enabled(on));
        if ended {
            self.row.finish();
        }
        ended
    }

    /// The row has a new layout. `still`: the bar's size and scale are what they were (a layout of another size is drawn at
    /// once); with motion off everything is. A change of what the row is made of starts a run from what is drawn now.
    pub(super) fn retarget(&mut self, layout: Option<Layout>, still: bool) {
        let animate = still && self.animator.as_ref().is_some_and(|a| a.is_enabled());
        match self.row.retarget(layout, animate) {
            Retarget::Same => {}
            Retarget::Snapped => {
                if let Some(a) = &mut self.animator {
                    a.cancel(RUN);
                }
            }
            Retarget::Started(duration) => {
                let started = self.animator.as_mut().is_some_and(|a| {
                    a.start(
                        RUN,
                        Anim::Tween {
                            from: Some(0.0),
                            to: 1.0,
                            duration,
                            curve: Curve::Linear,
                        },
                    )
                });
                // The animator did not take it (animations went off): the end is drawn at once.
                if !started {
                    self.row.finish();
                }
            }
        }
    }

    /// One frame of the clock at `now` (QPC, 100 ns): the run moves on, or ends.
    pub(super) fn tick(&mut self, now: i64) -> Tick {
        let Self { row, animator, .. } = self;
        let Some(a) = animator.as_mut().filter(|a| a.is_animating()) else {
            return Tick::Idle;
        };
        if a.on_frame(now) {
            row.set_progress(a.value(RUN).unwrap_or(1.0));
            Tick::Moving
        } else {
            row.finish();
            Tick::Done
        }
    }

    /// A run is on: the icons are not under the pointer ([`live`](crate::top_bar::tray_motion::live)).
    pub(super) fn running(&self) -> bool {
        self.row.is_running()
    }

    /// What the row looks like while a run is on.
    pub(super) fn drawn(&self) -> Option<&Drawn> {
        self.row.drawn()
    }

    /// How far the media item, left of the row, is drawn from its place in the frame while a run is on, in pixels (0 at
    /// rest): it slides with the row's edge.
    pub(super) fn neighbour_shift(&self) -> f32 {
        self.row.neighbour_shift()
    }

    /// Something holds the clock (tests).
    #[cfg(test)]
    pub(super) fn is_animating(&self) -> bool {
        self.animator.as_ref().is_some_and(|a| a.is_animating())
    }

    /// The pictures of what the row shows, so an icon that leaves the list can still be drawn on its way out. At rest only
    /// the current ones are kept.
    pub(super) fn remember(&mut self, icons: &[IconView]) {
        if !self.row.is_running() {
            self.pictures.clear();
        }
        for v in icons.iter().take(MAX_INLINE) {
            if let Some(img) = &v.image {
                self.pictures.insert(v.key.clone(), img.clone());
            }
        }
    }

    pub(super) fn pictures(&self) -> &HashMap<IconKey, Arc<Image>> {
        &self.pictures
    }
}

impl BarState {
    /// `motion.fps_ratio` of `device`, this bar's monitor, on the refresh rate that monitor had at the last layout.
    pub(super) fn sync_limit(&mut self, device: &str, ratio: &FpsRatio) {
        let hz = self.refresh_hz;
        self.limit
            .set(dbb_config::effective_ratio(ratio.get(device), hz), hz);
    }
}

impl TopBars {
    /// The clock of the rows' runs, made when the first bar is laid out (a parked thread: it posts nothing until a run holds
    /// it); `None` inside while the app window does not exist or the clock could not be made.
    pub(super) fn motion_clock(&mut self) -> TrayClock {
        let app = msgs::app_hwnd();
        if self.motion_clock.is_none() && app != 0 {
            self.motion_clock = Some(TrayClock::make(app));
        }
        self.motion_clock.clone().unwrap_or(TrayClock(None))
    }

    /// The frame clock for the bars' motion over a fullscreen app (`app::bars_anim`), which shares it: its frames arrive
    /// as [`WM_APP_TRAY_FRAME`] and nothing is posted while no run holds it. `None`: it could not be made (no motion).
    pub(crate) fn frame_clock(&mut self) -> Option<TrayClock> {
        Some(self.motion_clock()).filter(TrayClock::is_live)
    }

    /// Motion is on: "Animation effects" is and the clock exists.
    pub(super) fn motion_on(&mut self) -> bool {
        !self.animations_off && self.motion_clock().is_live()
    }

    /// `UISettings.AnimationsEnabled` and `motion.animations` (`on` is both), with the dock's (`app.sync_animations`). Off:
    /// runs that are on end where they were going and the rows change at once from then on; the bars that were mid-run
    /// are drawn again. `motion.speed` is read from `settings` for the runs that start from now on.
    pub fn set_animations(&mut self, bars: &mut [BarWindow], settings: &Settings, on: bool) {
        self.animations_off = !on;
        let live = self.motion_clock.as_ref().is_some_and(TrayClock::is_live);
        let mut ended = Vec::new();
        for (device, st) in self.states.iter_mut() {
            st.motion.set_speed(settings.motion.speed);
            st.sync_limit(device, &settings.motion.fps_ratio);
            if st.motion.set_enabled(on && live) {
                ended.push(device.clone());
            }
        }
        if !ended.is_empty() {
            self.refresh_of_devices(bars, settings, &ended);
            self.rehover(bars, settings);
        }
    }

    /// One frame of the top bars' clock ([`WM_APP_TRAY_FRAME`]): acknowledged once, then every bar whose run is on advances
    /// and draws; the others do nothing. When a run ended the pointer is looked up again (the icons were out of its reach).
    /// Returns the frame when it is the latest posted (the app hands it to the bars' motion over a fullscreen app, which
    /// shares the clock and must not acknowledge it again), `None` for a stale one or without a clock.
    pub(super) fn on_tray_frame(
        &mut self,
        wp: usize,
        lp: isize,
        bars: &mut [BarWindow],
        settings: &Settings,
    ) -> Option<Frame> {
        let frame = fresh_frame(self.motion_clock.as_ref()?, wp, lp)?;
        let mut ended = false;
        for bar in bars.iter_mut() {
            let Some(st) = self.states.get_mut(&bar.device) else {
                continue;
            };
            let tick = st.motion.tick(frame.target);
            if tick == Tick::Idle {
                continue;
            }
            ended |= tick == Tick::Done;
            // A bar with a frame-rate limit draws on some ticks only; the tick that ends its run always draws.
            if !st
                .limit
                .should_draw(frame.target, frame.period, tick == Tick::Moving)
            {
                continue;
            }
            present(
                st,
                bar,
                settings,
                &self.clock_text,
                self.fronts.get(&bar.device),
                &self.status,
            );
        }
        if ended {
            self.rehover(bars, settings);
        }
        Some(frame)
    }
}

/// The frame a message of the clock carries, acknowledged: `None` for an older frame than the latest posted, arriving
/// late (the newer one draws).
pub(super) fn fresh_frame(clock: &impl ClockControl, wp: usize, lp: isize) -> Option<Frame> {
    clock
        .ack(LPARAM(lp))
        .then(|| Frame::from_message(WPARAM(wp), LPARAM(lp)))
}

//! The motion of one bar that comes or goes over a fullscreen app (docs/shell-design.md 4.4, "The bars' motion"). Pure:
//! no window, no clock of its own; the animator takes the frame clock it is given ([`ClockControl`]).
//!
//! The value is how present the bar is: 1 is the bar as it always is (at rest the value is always 1), 0 is the bar out of
//! sight (a top bar just above its monitor, a dock just below it, fully faded). A [`Move`] of a summon
//! ([`FullscreenState`](super::FullscreenState) says which) starts a run of the dock's reveal timing and easing
//! (`Anim::slide`); a run that is turned round goes back from where it is. The topmost the bar needs
//! ([`Presence::settle`]) stays on while a run goes out, and drops when it ends ([`Outcome::Arrived`]).
//!
//! Instant, as before: a fullscreen app that is not a summon's doing, motion off ("Animation effects", reduced motion, no
//! frame clock), a bar that was not on top, and a summon-in of a dock that has its own reveal.

use std::time::Duration;

use crate::anim::{Anim, AnimId, Animator, ClockControl, Curve, FrameLimit, SLIDE_DURATION};

/// The one run of a bar.
const RUN: AnimId = AnimId(0x4241_5253_5052_4e43);

/// The shortest run: a turn-round close to its end still moves a little, never a jump (a share of [`SLIDE_DURATION`]).
const MIN_SHARE: f32 = 0.2;

/// What a judging of the monitor decided for its bars.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Move {
    /// The summon brought the bars up.
    In,
    /// The summon ended while a fullscreen app is in front: the bars go.
    Out,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Phase {
    #[default]
    Rest,
    Coming,
    Going,
}

impl Phase {
    fn of(mv: Move) -> Self {
        match mv {
            Move::In => Phase::Coming,
            Move::Out => Phase::Going,
        }
    }

    fn arrived(self) -> Option<Move> {
        match self {
            Phase::Rest => None,
            Phase::Coming => Some(Move::In),
            Phase::Going => Some(Move::Out),
        }
    }
}

/// What a frame did to a bar's run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// No run: nothing to do.
    Idle,
    /// The run goes on, the frame limit skips this tick.
    Skip,
    /// The run goes on: draw [`Presence::value`].
    Draw,
    /// The run ended with this frame (the bar is at rest again: the value is 1).
    Arrived(Move),
}

/// The motion of one bar.
pub struct Presence<C: ClockControl> {
    anim: Animator<C>,
    phase: Phase,
    /// The bar is topmost, as the last [`Presence::settle`] said.
    up: bool,
    limit: FrameLimit,
}

impl<C: ClockControl> Presence<C> {
    /// A bar at rest on `clock`. `on`: motion is allowed (animations on and a clock that runs).
    pub fn new(clock: C, on: bool, speed: f32) -> Self {
        let mut anim = Animator::new(clock);
        anim.set_speed(speed);
        anim.set_enabled(on);
        Self {
            anim,
            phase: Phase::Rest,
            up: false,
            limit: FrameLimit::default(),
        }
    }

    /// Motion on or off. Off ends a run where it was going; the move that ended is returned (the caller applies its end).
    pub fn set_enabled(&mut self, on: bool) -> Option<Move> {
        if self.anim.set_enabled(on) {
            return self.arrive();
        }
        None
    }

    /// `motion.speed`, for the runs that start from now on.
    pub fn set_speed(&mut self, k: f32) {
        self.anim.set_speed(k);
    }

    /// `motion.fps_ratio` of the bar's monitor on its refresh rate.
    pub fn set_limit(&mut self, ratio: f32, refresh_hz: u32) {
        self.limit.set(ratio, refresh_hz);
    }

    /// Acknowledges a frame of the clock; `false`: an older one than the latest posted, to skip.
    pub fn ack(&self, lparam: windows::Win32::Foundation::LPARAM) -> bool {
        self.anim.clock().ack(lparam)
    }

    /// A run is on (the clock is held).
    pub fn is_running(&self) -> bool {
        self.phase != Phase::Rest
    }

    /// The bar is on its way out: it stays topmost until the run ends.
    pub fn is_going(&self) -> bool {
        self.phase == Phase::Going
    }

    /// How present the bar is: 1 at rest.
    pub fn value(&self) -> f32 {
        match self.phase {
            Phase::Rest => 1.0,
            _ => self.anim.value(RUN).unwrap_or(1.0),
        }
    }

    /// The rule says the bar is topmost (`up`) or not, and the judging that led here may have made a [`Move`] of it.
    /// Returns whether the bar is topmost now: a run that goes out holds it. `slides_in`: a summon-in is a run of ours
    /// (not a dock's own reveal). Every other change is instant, and a run that the rule does not contradict goes on
    /// through the calls that say nothing new (a layout pass).
    pub fn settle(&mut self, up: bool, mv: Option<Move>, slides_in: bool) -> bool {
        let on = self.anim.is_enabled();
        match (mv, up) {
            (Some(Move::In), true) if on && slides_in => self.begin(Move::In),
            (Some(Move::Out), false) if on && self.up => self.begin(Move::Out),
            _ => match (self.phase, up) {
                (Phase::Coming, true) | (Phase::Going, false) => {}
                _ => self.snap(up),
            },
        }
        self.up
    }

    /// One frame at `now` (QPC, 100 ns) of a clock whose ticks are `period` apart.
    pub fn on_frame(&mut self, now: i64, period: i64) -> Outcome {
        if self.phase == Phase::Rest {
            return Outcome::Idle;
        }
        let running = self.anim.on_frame(now);
        let draws = self.limit.tick(now, period, running, false);
        if !running {
            return self.arrive().map_or(Outcome::Idle, Outcome::Arrived);
        }
        if draws {
            Outcome::Draw
        } else {
            Outcome::Skip
        }
    }

    /// Starts the run of `mv` from where the bar is: out of sight for a bar that was at rest and comes, as it is for one
    /// that was on its way the other way.
    fn begin(&mut self, mv: Move) {
        if self.phase == Phase::of(mv) {
            return;
        }
        let from = match (self.phase, mv) {
            (Phase::Rest, Move::In) => 0.0,
            (Phase::Rest, Move::Out) => 1.0,
            _ => self.value(),
        };
        let to = if mv == Move::In { 1.0 } else { 0.0 };
        self.phase = Phase::of(mv);
        self.up = true;
        let share = (to - from).abs().max(MIN_SHARE);
        let started = self.anim.start(
            RUN,
            Anim::Tween {
                from: Some(from),
                to,
                duration: Duration::from_secs_f32(SLIDE_DURATION.as_secs_f32() * share),
                curve: Curve::EaseOut,
            },
        );
        if !started {
            self.arrive();
        }
    }

    /// The run is over where it was going: at rest, topmost only when it came.
    fn arrive(&mut self) -> Option<Move> {
        let mv = self.phase.arrived()?;
        self.anim.cancel(RUN);
        self.phase = Phase::Rest;
        self.up = mv == Move::In;
        // The frame limit starts its next run from rest.
        self.limit.tick(0, 0, false, false);
        Some(mv)
    }

    /// No run, the bar is as the rule says.
    fn snap(&mut self, up: bool) {
        self.anim.cancel(RUN);
        self.phase = Phase::Rest;
        self.up = up;
    }
}

/// How far a bar of `travel` pixels is shifted for `value` (0 to 1): `-travel` (up, the top bar) or `travel` (down, the
/// dock) at 0, none at 1.
pub fn shift(value: f32, travel: f32, down: bool) -> f32 {
    let away = travel * (1.0 - value.clamp(0.0, 1.0));
    if down {
        away
    } else {
        -away
    }
}

#[cfg(test)]
mod tests;

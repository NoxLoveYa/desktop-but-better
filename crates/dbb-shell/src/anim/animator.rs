//! The animator (docs/shell-design.md 9, "Animation"): the animations of the UI thread, driven by the
//! frames of a [`dbb_win::frame_clock::FrameClock`].
//!
//! * `start(id, Anim)` begins or replaces the animation of `id`; `cancel(id)` drops it and its value.
//! * The clock runs exactly while at least one animation runs: the animator takes one hold on it with the
//!   first animation and gives it back with the last (in `on_frame`, `cancel` or `set_enabled`).
//! * Time is the frame's target time (QPC, 100 ns): every surface drawn for a frame reads the same
//!   instant. An animation starts at the first frame after `start`, not at the time of the call, so a
//!   tween never skips its first steps.
//! * `AnimationsEnabled` off ([`Animator::set_enabled`]): `start` jumps to the end value and holds no
//!   clock. A bounce ends on the ground (value 0), so with animations off an app that is starting shows no
//!   bounce.
//! * Per frame the animator does a few float operations per running animation and allocates nothing;
//!   layout and text are prepared before the tick (frame clock rules).
//!
//! A finished animation keeps its last value (`value(id)`) until `cancel`, so a later tween or spring can
//! start from it and a reader can draw it.

use std::{collections::HashMap, time::Duration};

use dbb_win::frame_clock::{Frame, FrameClock};
use windows::Win32::Foundation::{LPARAM, WPARAM};

use super::curves::{
    bounce_height, Curve, Spring, PRESS_DURATION, PRESS_SCALE, SLIDE_DURATION,
    SPRING_DAMPING_RATIO, SPRING_STIFFNESS,
};

/// 100 ns units per second.
const UNITS_PER_SECOND: f64 = 10_000_000.0;

/// What the animator needs from a frame clock; [`FrameClock`] implements it, tests use a fake.
pub trait ClockControl {
    /// One more running animation (the first one switches the clock on).
    fn acquire(&self);
    /// One animation fewer (the last one parks the clock).
    fn release(&self);
    /// The handler of the frame message is done with it. `false`: an older frame than the latest posted; skip it.
    fn ack(&self, lparam: LPARAM) -> bool;
}

impl ClockControl for FrameClock {
    fn acquire(&self) {
        FrameClock::acquire(self);
    }
    fn release(&self) {
        FrameClock::release(self);
    }
    fn ack(&self, lparam: LPARAM) -> bool {
        FrameClock::ack(self, lparam)
    }
}

/// The key of an animation: what the caller animates (an icon's scale, the dock's slide, ...). The caller
/// builds the number; the animator only compares it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct AnimId(pub u64);

/// What to animate. `from: None` starts at the id's current value, or at `to` (nothing to animate) when
/// the id has none.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Anim {
    /// `from` to `to` over `duration` along `curve`.
    Tween {
        from: Option<f32>,
        to: f32,
        duration: Duration,
        curve: Curve,
    },
    /// A damped spring toward `to`. Restarting a running spring keeps its velocity, so a target that
    /// follows the cursor stays smooth.
    Spring {
        from: Option<f32>,
        to: f32,
        stiffness: f32,
        damping_ratio: f32,
    },
    /// The launch bounce: the value is the height of the hop, 0 to 1, and 0 at rest. `hops`: how many
    /// 0.8 s hops, or `None` to repeat until `cancel`.
    Bounce { hops: Option<u32> },
    /// No motion: a run that holds the clock until `cancel`, so the frames of something that changes outside the
    /// animator (a drag that follows the cursor) come from the clock and its frame limit. The value is 0.
    Hold,
}

impl Anim {
    /// Tween to `to` from the current value.
    pub fn tween_to(to: f32, duration: Duration, curve: Curve) -> Self {
        Anim::Tween {
            from: None,
            to,
            duration,
            curve,
        }
    }

    /// The slide of the dock between monitors: `from` to `to` in 200 ms, ease-out.
    pub fn slide(from: f32, to: f32) -> Self {
        Anim::Tween {
            from: Some(from),
            to,
            duration: SLIDE_DURATION,
            curve: Curve::EaseOut,
        }
    }

    /// Press: to 92 % while the button is down, back to 100 % on release.
    pub fn press(down: bool) -> Self {
        let to = if down { PRESS_SCALE } else { 1.0 };
        Anim::tween_to(to, PRESS_DURATION, Curve::EaseOut)
    }

    /// The follow of a magnified icon toward `to` (default stiffness and damping).
    pub fn follow(to: f32) -> Self {
        Anim::Spring {
            from: None,
            to,
            stiffness: SPRING_STIFFNESS,
            damping_ratio: SPRING_DAMPING_RATIO,
        }
    }

    /// The bounce of an app that is starting, until it is cancelled.
    pub fn bounce() -> Self {
        Anim::Bounce { hops: None }
    }
}

#[derive(Clone, Copy, Debug)]
enum Run {
    Tween {
        from: f32,
        to: f32,
        duration: i64,
        curve: Curve,
        start: Option<i64>,
    },
    Spring {
        spring: Spring,
        last: Option<i64>,
    },
    Bounce {
        hops: Option<u32>,
        start: Option<i64>,
        /// `motion.speed` when it started: the hop lasts `BOUNCE_HOP / speed`.
        speed: f32,
    },
    Hold,
}

#[derive(Clone, Copy, Debug)]
struct Slot {
    value: f32,
    run: Option<Run>,
}

/// The animations of one UI thread. See the module comment.
pub struct Animator<C: ClockControl> {
    clock: C,
    slots: HashMap<AnimId, Slot>,
    /// Slots with a run.
    running: usize,
    /// This animator holds the clock.
    held: bool,
    enabled: bool,
    /// `motion.speed`, read by `start`: 1 is the timing of the curves.
    speed: f32,
}

impl<C: ClockControl> Animator<C> {
    pub fn new(clock: C) -> Self {
        Self {
            clock,
            slots: HashMap::new(),
            running: 0,
            held: false,
            enabled: true,
            speed: 1.0,
        }
    }

    /// `motion.speed` (`k`): animations started from now on play `k` times as fast (a tween lasts `duration / k`, a
    /// spring gets `stiffness * k * k` so it settles `k` times faster, a bounce hop lasts `BOUNCE_HOP / k`). Running
    /// ones keep their timing. A value that is not positive and finite is ignored.
    pub fn set_speed(&mut self, k: f32) {
        if k.is_finite() && k > 0.0 {
            self.speed = k;
        }
    }

    #[cfg(test)]
    pub fn speed(&self) -> f32 {
        self.speed
    }

    pub fn clock(&self) -> &C {
        &self.clock
    }

    /// The current value of `id`, running or finished; `None` before its first `start` and after
    /// `cancel`.
    pub fn value(&self, id: AnimId) -> Option<f32> {
        self.slots.get(&id).map(|s| s.value)
    }

    /// Something runs (and the clock with it).
    pub fn is_animating(&self) -> bool {
        self.running > 0
    }

    pub fn is_running(&self, id: AnimId) -> bool {
        self.slots.get(&id).is_some_and(|s| s.run.is_some())
    }

    pub fn is_enabled(&self) -> bool {
        self.enabled
    }

    /// `UISettings.AnimationsEnabled`. Turning it off finishes every running animation at once (value =
    /// end value) and parks the clock; returns `true` when something finished, so the caller draws once
    /// more.
    pub fn set_enabled(&mut self, enabled: bool) -> bool {
        self.enabled = enabled;
        if enabled || self.running == 0 {
            return false;
        }
        for slot in self.slots.values_mut() {
            if let Some(run) = slot.run.take() {
                slot.value = end_value(&run);
            }
        }
        self.running = 0;
        self.sync_clock();
        true
    }

    /// The run `anim` makes for `id`; `None` when there is nothing to animate (the end value is set at once).
    fn make_run(
        &mut self,
        id: AnimId,
        anim: Anim,
        previous: Option<Slot>,
        current: Option<f32>,
    ) -> Option<Run> {
        let run = match anim {
            Anim::Tween {
                from,
                to,
                duration,
                curve,
            } => {
                let from = from.or(current).unwrap_or(to);
                let duration = (units(duration) as f64 / f64::from(self.speed)).round() as i64;
                if duration <= 0 || (from - to).abs() < 1e-6 {
                    self.finish(id, to);
                    return None;
                }
                Run::Tween {
                    from,
                    to,
                    duration,
                    curve,
                    start: None,
                }
            }
            Anim::Spring {
                from,
                to,
                stiffness,
                damping_ratio,
            } => {
                let from = from.or(current).unwrap_or(to);
                // A running spring keeps its velocity and its clock.
                let (velocity, last) = match previous.and_then(|s| s.run) {
                    Some(Run::Spring { spring, last }) => (spring.velocity, last),
                    _ => (0.0, None),
                };
                let spring = Spring {
                    value: from,
                    velocity,
                    target: to,
                    stiffness: stiffness * self.speed * self.speed,
                    damping_ratio,
                };
                if spring.is_settled() {
                    self.finish(id, to);
                    return None;
                }
                Run::Spring { spring, last }
            }
            Anim::Bounce { hops } => {
                if hops == Some(0) {
                    self.finish(id, 0.0);
                    return None;
                }
                Run::Bounce {
                    hops,
                    start: None,
                    speed: self.speed,
                }
            }
            Anim::Hold => Run::Hold,
        };
        Some(run)
    }

    /// Starts `anim` for `id`, replacing the one that runs. When animations are off, or there is nothing
    /// to animate (zero duration, `from == to`, a settled spring, no hops), the end value is set at once
    /// and no clock is held. Returns `true` when the animation runs (frames will follow).
    pub fn start(&mut self, id: AnimId, anim: Anim) -> bool {
        let previous = self.slots.get(&id).copied();
        let current = previous.map(|s| s.value);
        let Some(run) = self.make_run(id, anim, previous, current) else {
            return false;
        };
        if !self.enabled {
            self.finish(id, end_value(&run));
            return false;
        }
        let value = match run {
            Run::Tween { from, .. } => from,
            Run::Spring { spring, .. } => spring.value,
            Run::Bounce { .. } | Run::Hold => 0.0,
        };
        let was_running = previous.is_some_and(|s| s.run.is_some());
        self.slots.insert(
            id,
            Slot {
                value,
                run: Some(run),
            },
        );
        if !was_running {
            self.running += 1;
        }
        self.sync_clock();
        true
    }

    /// Stops the animation of `id` and forgets its value.
    pub fn cancel(&mut self, id: AnimId) {
        if let Some(slot) = self.slots.remove(&id) {
            if slot.run.is_some() {
                self.running -= 1;
                self.sync_clock();
            }
        }
    }

    /// A frame at `now` (QPC, 100 ns, [`Frame::target`]): advances every running animation. Returns
    /// whether any still runs; when it returns `false` the clock has been given back (it parks within one
    /// frame). The caller draws after every call, the last one included.
    pub fn on_frame(&mut self, now: i64) -> bool {
        for slot in self.slots.values_mut() {
            let Some(run) = &mut slot.run else {
                continue;
            };
            let (value, done) = advance(run, now);
            slot.value = value;
            if done {
                slot.run = None;
                self.running -= 1;
            }
        }
        self.sync_clock();
        self.running > 0
    }

    /// The frame message of the clock (`WPARAM`, `LPARAM`): acknowledges it first (so the next frame can
    /// be posted), then [`Animator::on_frame`] at the frame's target time. The docks share one clock and
    /// one animator each: `DockUi` acknowledges once and calls `on_frame` per dock.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn on_frame_message(&mut self, wparam: WPARAM, lparam: LPARAM) -> bool {
        if !self.clock.ack(lparam) {
            // A frame that arrived late, after a newer one was posted: nothing to draw for it.
            return self.running > 0;
        }
        self.on_frame(Frame::from_message(wparam, lparam).target)
    }

    /// Sets `id` to a final `value` with no run (and ends the one that ran).
    fn finish(&mut self, id: AnimId, value: f32) {
        let was_running = self
            .slots
            .insert(id, Slot { value, run: None })
            .is_some_and(|s| s.run.is_some());
        if was_running {
            self.running -= 1;
            self.sync_clock();
        }
    }

    /// The clock is held exactly while something runs.
    fn sync_clock(&mut self) {
        let want = self.running > 0;
        if want && !self.held {
            self.clock.acquire();
            self.held = true;
        } else if !want && self.held {
            self.clock.release();
            self.held = false;
        }
    }
}

impl<C: ClockControl> Drop for Animator<C> {
    fn drop(&mut self) {
        if self.held {
            self.clock.release();
        }
    }
}

fn units(d: Duration) -> i64 {
    (d.as_nanos() / 100).min(i64::MAX as u128) as i64
}

fn end_value(run: &Run) -> f32 {
    match run {
        Run::Tween { to, .. } => *to,
        Run::Spring { spring, .. } => spring.target,
        Run::Bounce { .. } | Run::Hold => 0.0,
    }
}

/// The value of `run` at `now`, and whether it is finished (then the value is its end value).
fn advance(run: &mut Run, now: i64) -> (f32, bool) {
    match run {
        Run::Tween {
            from,
            to,
            duration,
            curve,
            start,
        } => {
            let start = *start.get_or_insert(now);
            let elapsed = now - start;
            if elapsed >= *duration {
                return (*to, true);
            }
            let t = (elapsed.max(0) as f64 / *duration as f64) as f32;
            (*from + (*to - *from) * curve.at(t), false)
        }
        Run::Spring { spring, last } => {
            let before = last.unwrap_or(now);
            // A frame time that goes back changes nothing.
            let at = before.max(now);
            spring.step(((at - before) as f64 / UNITS_PER_SECOND) as f32);
            *last = Some(at);
            if spring.is_settled() {
                (spring.target, true)
            } else {
                (spring.value, false)
            }
        }
        Run::Bounce { hops, start, speed } => {
            let start = *start.get_or_insert(now);
            let elapsed = ((now - start).max(0) as f64 / UNITS_PER_SECOND) as f32;
            bounce_height(elapsed * *speed, *hops)
        }
        Run::Hold => (0.0, false),
    }
}

#[cfg(test)]
mod tests;

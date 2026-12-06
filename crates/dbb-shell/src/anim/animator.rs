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
    },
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
}

impl<C: ClockControl> Animator<C> {
    pub fn new(clock: C) -> Self {
        Self {
            clock,
            slots: HashMap::new(),
            running: 0,
            held: false,
            enabled: true,
        }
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

    /// Starts `anim` for `id`, replacing the one that runs. When animations are off, or there is nothing
    /// to animate (zero duration, `from == to`, a settled spring, no hops), the end value is set at once
    /// and no clock is held. Returns `true` when the animation runs (frames will follow).
    pub fn start(&mut self, id: AnimId, anim: Anim) -> bool {
        let previous = self.slots.get(&id).copied();
        let current = previous.map(|s| s.value);
        let run = match anim {
            Anim::Tween {
                from,
                to,
                duration,
                curve,
            } => {
                let from = from.or(current).unwrap_or(to);
                let duration = units(duration);
                if duration <= 0 || (from - to).abs() < 1e-6 {
                    self.finish(id, to);
                    return false;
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
                    stiffness,
                    damping_ratio,
                };
                if spring.is_settled() {
                    self.finish(id, to);
                    return false;
                }
                Run::Spring { spring, last }
            }
            Anim::Bounce { hops } => {
                if hops == Some(0) {
                    self.finish(id, 0.0);
                    return false;
                }
                Run::Bounce { hops, start: None }
            }
        };
        if !self.enabled {
            self.finish(id, end_value(&run));
            return false;
        }
        let value = match run {
            Run::Tween { from, .. } => from,
            Run::Spring { spring, .. } => spring.value,
            Run::Bounce { .. } => 0.0,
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
        Run::Bounce { .. } => 0.0,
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
        Run::Bounce { hops, start } => {
            let start = *start.get_or_insert(now);
            let elapsed = ((now - start).max(0) as f64 / UNITS_PER_SECOND) as f32;
            bounce_height(elapsed, *hops)
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;

    const MS: i64 = 10_000;
    const FRAME: i64 = 166_667;

    /// A clock that only counts: `holds` mirrors `RunCount` of the real one.
    #[derive(Default)]
    struct FakeClock {
        holds: Cell<i32>,
        starts: Cell<u32>,
        parks: Cell<u32>,
        acks: Cell<u32>,
        /// The next acknowledgements are for frames older than the latest posted.
        stale: Cell<bool>,
    }

    impl FakeClock {
        fn running(&self) -> bool {
            self.holds.get() > 0
        }
    }

    impl ClockControl for FakeClock {
        fn acquire(&self) {
            if self.holds.get() == 0 {
                self.starts.set(self.starts.get() + 1);
            }
            self.holds.set(self.holds.get() + 1);
        }
        fn release(&self) {
            self.holds.set(self.holds.get() - 1);
            assert!(self.holds.get() >= 0, "release without acquire");
            if self.holds.get() == 0 {
                self.parks.set(self.parks.get() + 1);
            }
        }
        fn ack(&self, _lparam: LPARAM) -> bool {
            self.acks.set(self.acks.get() + 1);
            !self.stale.get()
        }
    }

    fn animator() -> Animator<FakeClock> {
        Animator::new(FakeClock::default())
    }

    /// The clock runs exactly while the set is non-empty.
    fn assert_synced(a: &Animator<FakeClock>) {
        assert_eq!(a.clock().running(), a.is_animating());
        assert!(
            a.clock().holds.get() <= 1,
            "the animator holds the clock once"
        );
    }

    const A: AnimId = AnimId(1);
    const B: AnimId = AnimId(2);

    fn tween(from: f32, to: f32, ms: u64) -> Anim {
        Anim::Tween {
            from: Some(from),
            to,
            duration: Duration::from_millis(ms),
            curve: Curve::Linear,
        }
    }

    #[test]
    fn a_tween_runs_from_the_first_frame_to_its_end() {
        let mut a = animator();
        assert!(a.start(A, tween(0.0, 10.0, 100)));
        assert_synced(&a);
        assert_eq!(a.value(A), Some(0.0));
        // The first frame is time 0 of the animation, whatever its absolute time.
        let t0 = 5_000_000_000;
        assert!(a.on_frame(t0));
        assert_eq!(a.value(A), Some(0.0));
        assert!(a.on_frame(t0 + 50 * MS));
        assert!((a.value(A).unwrap() - 5.0).abs() < 1e-4);
        assert_synced(&a);
        // The end frame gives the exact end value and parks the clock.
        assert!(!a.on_frame(t0 + 100 * MS));
        assert_eq!(a.value(A), Some(10.0));
        assert!(!a.is_running(A));
        assert_synced(&a);
        // A late frame cannot overshoot, and a finished animation stays put.
        assert!(!a.on_frame(t0 + 900 * MS));
        assert_eq!(a.value(A), Some(10.0));
    }

    #[test]
    fn the_clock_runs_exactly_while_the_set_is_not_empty() {
        let mut a = animator();
        assert!(!a.clock().running());
        a.start(A, tween(0.0, 1.0, 100));
        a.start(B, tween(0.0, 1.0, 300));
        assert_synced(&a);
        assert_eq!(a.clock().starts.get(), 1, "one start for two animations");
        a.on_frame(0);
        // A ends, B runs on: the clock stays.
        assert!(a.on_frame(100 * MS));
        assert!(!a.is_running(A) && a.is_running(B));
        assert_synced(&a);
        assert_eq!(a.clock().parks.get(), 0);
        // B ends: parked, exactly once.
        assert!(!a.on_frame(300 * MS));
        assert_synced(&a);
        assert_eq!(a.clock().parks.get(), 1);
        // Frames with nothing running do nothing.
        assert!(!a.on_frame(400 * MS));
        assert_eq!(a.clock().parks.get(), 1);
        // A new animation starts the clock again.
        a.start(A, tween(0.0, 1.0, 100));
        assert_eq!(a.clock().starts.get(), 2);
        assert_synced(&a);
    }

    #[test]
    fn cancel_drops_the_value_and_parks_with_the_last_animation() {
        let mut a = animator();
        a.start(A, tween(0.0, 1.0, 100));
        a.start(B, tween(0.0, 1.0, 100));
        a.cancel(A);
        assert_eq!(a.value(A), None);
        assert_synced(&a);
        assert!(a.clock().running());
        a.cancel(B);
        assert_synced(&a);
        assert!(!a.clock().running());
        // Cancelling what is not there, or twice, changes nothing.
        a.cancel(B);
        a.cancel(AnimId(99));
        assert_eq!(a.clock().parks.get(), 1);
        // Cancelling a finished animation forgets its value without touching the clock.
        a.start(A, tween(0.0, 1.0, 10));
        a.on_frame(0);
        a.on_frame(10 * MS);
        a.cancel(A);
        assert_eq!(a.value(A), None);
        assert_eq!(a.clock().parks.get(), 2);
    }

    #[test]
    fn restarting_an_id_does_not_count_it_twice() {
        let mut a = animator();
        a.start(A, tween(0.0, 1.0, 100));
        a.start(A, tween(0.0, 1.0, 100));
        assert_eq!(a.clock().holds.get(), 1);
        a.cancel(A);
        assert!(!a.clock().running());
    }

    #[test]
    fn a_tween_without_from_starts_at_the_current_value() {
        let mut a = animator();
        // Unknown id: nothing to animate, the value jumps and no clock runs.
        assert!(!a.start(A, Anim::tween_to(0.92, PRESS_DURATION, Curve::EaseOut)));
        assert_eq!(a.value(A), Some(0.92));
        assert!(!a.clock().running());
        a.start(A, Anim::press(false));
        a.on_frame(0);
        assert_eq!(a.value(A), Some(0.92));
        a.on_frame(50 * MS);
        let mid = a.value(A).unwrap();
        assert!(mid > 0.92 && mid < 1.0);
        // Replaced halfway: continues from the current value.
        a.start(A, Anim::press(true));
        assert_eq!(a.value(A), Some(mid));
        a.on_frame(60 * MS);
        a.on_frame(60 * MS + PRESS_DURATION.as_millis() as i64 * MS);
        assert_eq!(a.value(A), Some(PRESS_SCALE));
        assert!(!a.is_animating());
        assert_synced(&a);
    }

    #[test]
    fn nothing_to_animate_holds_no_clock() {
        let mut a = animator();
        assert!(!a.start(A, tween(1.0, 1.0, 100)));
        assert!(!a.start(A, tween(0.0, 5.0, 0)));
        assert_eq!(a.value(A), Some(5.0));
        assert!(!a.start(B, Anim::Bounce { hops: Some(0) }));
        assert_eq!(a.clock().starts.get(), 0);
        // A running animation replaced by a no-op ends and gives the clock back.
        a.start(A, tween(0.0, 1.0, 100));
        assert!(a.clock().running());
        assert!(!a.start(A, tween(0.0, 3.0, 0)));
        assert_eq!(a.value(A), Some(3.0));
        assert_synced(&a);
        assert!(!a.clock().running());
    }

    #[test]
    fn animations_off_jump_to_the_end_without_a_clock() {
        let mut a = animator();
        a.set_enabled(false);
        assert!(!a.start(A, tween(0.0, 10.0, 100)));
        assert_eq!(a.value(A), Some(10.0));
        assert!(!a.start(A, Anim::slide(100.0, 0.0)));
        assert_eq!(a.value(A), Some(0.0));
        a.start(B, Anim::follow(1.6));
        assert_eq!(a.value(B), Some(1.6));
        a.start(B, Anim::bounce());
        assert_eq!(a.value(B), Some(0.0));
        assert_eq!(a.clock().starts.get(), 0);
        assert!(!a.is_animating());
    }

    #[test]
    fn turning_animations_off_finishes_the_running_ones() {
        let mut a = animator();
        a.start(A, tween(0.0, 10.0, 100));
        a.start(B, Anim::bounce());
        a.start(
            AnimId(3),
            Anim::Spring {
                from: Some(1.0),
                to: 1.6,
                stiffness: 900.0,
                damping_ratio: 1.0,
            },
        );
        a.on_frame(0);
        a.on_frame(20 * MS);
        assert!(a.set_enabled(false));
        assert_eq!(a.value(A), Some(10.0));
        assert_eq!(a.value(B), Some(0.0));
        assert_eq!(a.value(AnimId(3)), Some(1.6));
        assert!(!a.is_animating());
        assert_synced(&a);
        assert_eq!(a.clock().parks.get(), 1);
        // Nothing more to finish; turning it back on starts nothing.
        assert!(!a.set_enabled(false));
        assert!(!a.set_enabled(true));
        assert!(!a.is_animating());
        assert!(a.start(A, tween(0.0, 1.0, 100)));
    }

    #[test]
    fn a_spring_follows_a_moving_target_and_settles() {
        let mut a = animator();
        a.start(
            A,
            Anim::Spring {
                from: Some(1.0),
                to: 1.6,
                stiffness: 900.0,
                damping_ratio: 1.0,
            },
        );
        let mut now = 0;
        a.on_frame(now);
        let mut last = 1.0;
        let mut frames = 0;
        // Retarget on the way, as the cursor moves: no jump in the value.
        loop {
            now += FRAME;
            frames += 1;
            if frames == 6 {
                let before = a.value(A).unwrap();
                a.start(A, Anim::follow(1.2));
                assert_eq!(a.value(A), Some(before));
            }
            let running = a.on_frame(now);
            let v = a.value(A).unwrap();
            assert!((v - last).abs() < 0.2, "no jump at frame {frames}");
            last = v;
            if !running {
                break;
            }
            assert!(frames < 120, "settles");
        }
        assert_eq!(a.value(A), Some(1.2));
        assert_synced(&a);
        assert!(!a.clock().running());
    }

    #[test]
    fn the_bounce_repeats_until_cancelled() {
        let mut a = animator();
        a.start(A, Anim::bounce());
        let mut now = 0;
        let mut peak: f32 = 0.0;
        // 5 s at 60 frames a second.
        for _ in 0..300 {
            assert!(a.on_frame(now), "still bouncing");
            let v = a.value(A).unwrap();
            assert!((0.0..=1.0).contains(&v));
            peak = peak.max(v);
            now += FRAME;
        }
        assert!(peak > 0.99);
        assert_synced(&a);
        a.cancel(A);
        assert!(!a.clock().running());
    }

    #[test]
    fn a_counted_bounce_ends_on_the_ground() {
        let mut a = animator();
        a.start(A, Anim::Bounce { hops: Some(2) });
        a.on_frame(0);
        assert!(a.on_frame(1_000 * MS));
        assert!(a.value(A).unwrap() > 0.0);
        assert!(!a.on_frame(1_600 * MS));
        assert_eq!(a.value(A), Some(0.0));
        assert_synced(&a);
    }

    #[test]
    fn a_frame_time_that_goes_back_changes_nothing() {
        let mut a = animator();
        a.start(
            A,
            Anim::Spring {
                from: Some(0.0),
                to: 1.0,
                stiffness: 900.0,
                damping_ratio: 1.0,
            },
        );
        a.on_frame(1_000 * MS);
        a.on_frame(1_016 * MS);
        let v = a.value(A).unwrap();
        a.on_frame(1_000 * MS);
        assert_eq!(a.value(A), Some(v));
    }

    #[test]
    fn the_frame_message_acks_first_and_reads_the_target() {
        let mut a = animator();
        a.start(A, tween(0.0, 10.0, 100));
        let frame = |target| {
            Frame {
                target,
                period: FRAME,
                from_timeout: false,
            }
            .to_message()
        };
        let (w, l) = frame(7_000_000);
        assert!(a.on_frame_message(w, l));
        assert_eq!(a.clock().acks.get(), 1);
        let (w, l) = frame(7_000_000 + 100 * MS);
        assert!(!a.on_frame_message(w, l));
        assert_eq!(a.clock().acks.get(), 2);
        assert_eq!(a.value(A), Some(10.0));
        // A timeout frame is a frame like any other.
        let (w, l) = Frame {
            target: 8_000_000,
            period: FRAME,
            from_timeout: true,
        }
        .to_message();
        assert!(!a.on_frame_message(w, l));
    }

    #[test]
    fn a_stale_frame_is_acknowledged_but_not_drawn() {
        let mut a = animator();
        a.start(A, tween(0.0, 10.0, 100));
        a.clock().stale.set(true);
        let frame = |target| {
            Frame {
                target,
                period: FRAME,
                from_timeout: false,
            }
            .to_message()
        };
        let (w, l) = frame(7_000_000 + 100 * MS);
        // The stale frame is acknowledged and nothing advances: it does not even start the tween's clock.
        assert!(
            a.on_frame_message(w, l),
            "still animating: nothing was drawn"
        );
        assert_eq!(a.clock().acks.get(), 1);
        a.clock().stale.set(false);
        let (w0, l0) = frame(7_000_000);
        assert!(a.on_frame_message(w0, l0));
        assert!(
            !a.on_frame_message(w, l),
            "the real frame at +100 ms ends it"
        );
        assert_eq!(a.value(A), Some(10.0));
    }

    #[test]
    fn dropping_gives_the_clock_back() {
        let clock = FakeClock::default();
        {
            let mut a = Animator::new(&clock);
            a.start(A, tween(0.0, 1.0, 100));
            assert!(clock.running());
        }
        assert!(!clock.running());
    }

    impl ClockControl for &FakeClock {
        fn acquire(&self) {
            FakeClock::acquire(self);
        }
        fn release(&self) {
            FakeClock::release(self);
        }
        fn ack(&self, lparam: LPARAM) -> bool {
            FakeClock::ack(self, lparam)
        }
    }
}

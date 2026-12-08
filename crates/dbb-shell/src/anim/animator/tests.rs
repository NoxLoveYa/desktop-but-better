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
fn a_hold_keeps_the_clock_until_cancelled_and_moves_nothing() {
    let mut a = animator();
    assert!(a.start(A, Anim::Hold));
    assert_synced(&a);
    for k in 0..100 {
        assert!(a.on_frame(k * FRAME), "a hold never ends by itself");
        assert_eq!(a.value(A), Some(0.0));
    }
    assert!(a.clock().running());
    a.cancel(A);
    assert!(!a.clock().running());
    // With animations off nothing runs: no clock is held.
    a.set_enabled(false);
    assert!(!a.start(A, Anim::Hold));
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

/// Frames (at 60 per second) a spring from 1 to 1.6 needs to settle, at `speed`.
fn spring_frames(speed: f32) -> u32 {
    let mut a = animator();
    a.set_speed(speed);
    a.start(
        A,
        Anim::Spring {
            from: Some(1.0),
            to: 1.6,
            stiffness: 900.0,
            damping_ratio: 0.85,
        },
    );
    let (mut now, mut frames) = (0, 0);
    a.on_frame(now);
    while a.on_frame(now) {
        now += FRAME;
        frames += 1;
        assert!(frames < 600, "settles");
    }
    assert_eq!(a.value(A), Some(1.6));
    frames
}

#[test]
fn at_speed_2_a_200_ms_tween_ends_at_100_ms_and_at_half_speed_at_400() {
    let mut a = animator();
    a.set_speed(2.0);
    assert!(a.start(A, tween(0.0, 10.0, 200)));
    a.on_frame(0);
    assert!(a.on_frame(99 * MS));
    assert!((a.value(A).unwrap() - 9.9).abs() < 1e-3, "99 of 100 ms");
    assert!(!a.on_frame(100 * MS));
    assert_eq!(a.value(A), Some(10.0));
    assert_synced(&a);
    // Slow: a 200 ms tween takes 400.
    a.set_speed(0.5);
    assert!(a.start(B, tween(0.0, 10.0, 200)));
    a.on_frame(1_000 * MS);
    assert!(a.on_frame(1_399 * MS));
    assert!(!a.on_frame(1_400 * MS));
}

#[test]
fn at_speed_2_a_spring_settles_in_about_half_the_frames() {
    let (one, two) = (spring_frames(1.0), spring_frames(2.0));
    assert!(one > 10, "{one}");
    let ratio = f64::from(two) / f64::from(one);
    assert!((0.4..=0.6).contains(&ratio), "{two} frames against {one}");
}

#[test]
fn at_speed_2_a_bounce_hop_lasts_400_ms() {
    let mut a = animator();
    a.set_speed(2.0);
    a.start(A, Anim::Bounce { hops: Some(1) });
    a.on_frame(0);
    assert!(a.on_frame(399 * MS));
    // The top of the hop is half way: 200 ms.
    a.on_frame(200 * MS);
    assert!(a.value(A).unwrap() > 0.99);
    assert!(!a.on_frame(400 * MS));
    assert_eq!(a.value(A), Some(0.0));
    // At the default speed the same hop takes 800 ms.
    let mut b = animator();
    b.start(A, Anim::Bounce { hops: Some(1) });
    b.on_frame(0);
    assert!(b.on_frame(400 * MS));
    assert!(!b.on_frame(800 * MS));
}

#[test]
fn a_new_speed_changes_only_what_starts_later_and_a_bad_one_is_ignored() {
    let mut a = animator();
    a.start(A, tween(0.0, 10.0, 200));
    a.on_frame(0);
    a.set_speed(2.0);
    assert!(a.on_frame(199 * MS), "the running tween keeps its 200 ms");
    assert!(!a.on_frame(200 * MS));
    for bad in [0.0, -1.0, f32::NAN, f32::INFINITY] {
        a.set_speed(bad);
        assert_eq!(a.speed(), 2.0, "{bad}");
    }
    // The default is the timing of the curves.
    assert_eq!(animator().speed(), 1.0);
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

//! Pure curves (docs/shell-design.md 9, W10; docs/visual-design.md 1). No clock, no allocation: a curve maps
//! a progress or a time step to a value, and the animator supplies the time.

use std::time::Duration;

/// Press: the icon shrinks to this scale while the button is down (about 92 %).
pub const PRESS_SCALE: f32 = 0.92;
/// Press: time to shrink and to come back [U: tune].
pub const PRESS_DURATION: Duration = Duration::from_millis(100);
/// Slide of the dock between monitors, each way (about 200 ms, ease-out) [U: tune].
pub const SLIDE_DURATION: Duration = Duration::from_millis(200);
/// Reordering pinned icons: the icons that make room slide aside, and the dropped icon settles, in this time,
/// ease-out (visual-design 1).
pub const REORDER_DURATION: Duration = Duration::from_millis(150);
/// One hop of the launch bounce (about 0.8 s).
pub const BOUNCE_HOP: Duration = Duration::from_millis(800);
/// Hops per bounce: two. While the app is starting the bounce repeats until it is cancelled.
pub const BOUNCE_HOPS: u32 = 2;
/// Magnification follow: spring stiffness (mass 1, so the angular frequency is its square root, about
/// 30 rad/s) and damping ratio (slightly under 1: a trace of overshoot) [U: tune].
pub const SPRING_STIFFNESS: f32 = 900.0;
pub const SPRING_DAMPING_RATIO: f32 = 0.85;

/// A spring is settled when it is this close to the target (value) and this slow (value per second).
const SETTLE_DISTANCE: f32 = 1e-3;
const SETTLE_SPEED: f32 = 1e-2;
/// The damping ratio range: 1 is critical damping (no overshoot), the floor keeps the spring from ringing
/// for ever.
const MIN_DAMPING_RATIO: f32 = 0.05;

/// The shape of a tween.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Curve {
    Linear,
    /// Fast start, slow end (cubic).
    EaseOut,
}

impl Curve {
    /// `t` (0 to 1, clamped) -> progress (0 to 1). 0 gives 0 and 1 gives exactly 1; monotonic.
    pub fn at(self, t: f32) -> f32 {
        match self {
            Curve::Linear if t.is_finite() => t.clamp(0.0, 1.0),
            Curve::Linear => 0.0,
            Curve::EaseOut => ease_out(t),
        }
    }
}

/// Cubic ease-out: `1 - (1 - t)^3`, `t` clamped to 0..=1.
pub fn ease_out(t: f32) -> f32 {
    let t = if t.is_finite() {
        t.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let u = 1.0 - t;
    1.0 - u * u * u
}

/// The height of a hop, 0 to 1, at `phase` (0 to 1, clamped) of one hop: a parabola, 0 on the ground at
/// both ends and 1 at the top, as under gravity.
pub fn hop_height(phase: f32) -> f32 {
    let p = if phase.is_finite() {
        phase.clamp(0.0, 1.0)
    } else {
        0.0
    };
    4.0 * p * (1.0 - p)
}

/// The height of the launch bounce `elapsed` seconds in (0 to 1): hops of [`BOUNCE_HOP`] one after the other.
/// `hops`: how many, or `None` to repeat. Returns `(height, finished)`; a finished bounce is on the
/// ground.
pub fn bounce_height(elapsed: f32, hops: Option<u32>) -> (f32, bool) {
    let hop = BOUNCE_HOP.as_secs_f32();
    let elapsed = if elapsed.is_finite() {
        elapsed.max(0.0)
    } else {
        0.0
    };
    let n = elapsed / hop;
    if let Some(hops) = hops {
        if n >= hops as f32 {
            return (0.0, true);
        }
    }
    (hop_height(n.fract()), false)
}

/// A damped spring toward a target (mass 1): `x'' = -k (x - target) - 2 ζ ω x'`, with `ω = √k`. Stepped
/// with the exact solution, so any step size is stable and two half steps equal one whole step.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spring {
    pub value: f32,
    pub velocity: f32,
    pub target: f32,
    pub stiffness: f32,
    pub damping_ratio: f32,
}

impl Spring {
    pub fn new(value: f32, target: f32, stiffness: f32, damping_ratio: f32) -> Self {
        Self {
            value,
            velocity: 0.0,
            target,
            stiffness,
            damping_ratio,
        }
    }

    /// Advances by `dt` seconds (a negative or non-finite step changes nothing). Snaps to the target
    /// and stops when settled.
    pub fn step(&mut self, dt: f32) {
        if !dt.is_finite() || dt <= 0.0 || self.is_settled() {
            return;
        }
        let omega = self.stiffness.max(1e-3).sqrt();
        let zeta = self.damping_ratio.clamp(MIN_DAMPING_RATIO, 1.0);
        let d0 = (self.value - self.target) as f64;
        let v0 = self.velocity as f64;
        let (w, z, t) = (omega as f64, zeta as f64, dt as f64);
        let (d, v) = if zeta >= 1.0 {
            // Critical damping.
            let e = (-w * t).exp();
            let b = v0 + w * d0;
            (e * (d0 + b * t), e * (v0 - w * b * t))
        } else {
            let wd = w * (1.0 - z * z).sqrt();
            let e = (-z * w * t).exp();
            let (sin, cos) = (wd * t).sin_cos();
            let b = (v0 + z * w * d0) / wd;
            (
                e * (d0 * cos + b * sin),
                e * (v0 * cos - ((w * w * d0 + z * w * v0) / wd) * sin),
            )
        };
        self.value = self.target + d as f32;
        self.velocity = v as f32;
        if self.is_settled() {
            self.value = self.target;
            self.velocity = 0.0;
        }
    }

    pub fn is_settled(&self) -> bool {
        (self.value - self.target).abs() < SETTLE_DISTANCE && self.velocity.abs() < SETTLE_SPEED
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn curves_hit_their_ends_and_stay_inside() {
        for curve in [Curve::Linear, Curve::EaseOut] {
            assert_eq!(curve.at(0.0), 0.0);
            assert_eq!(curve.at(1.0), 1.0);
            assert_eq!(curve.at(-3.0), 0.0);
            assert_eq!(curve.at(7.0), 1.0);
            assert_eq!(curve.at(f32::NAN), 0.0);
        }
    }

    #[test]
    fn curves_are_monotonic() {
        for curve in [Curve::Linear, Curve::EaseOut] {
            let mut last = -1.0;
            for i in 0..=1000 {
                let v = curve.at(i as f32 / 1000.0);
                assert!(v >= last, "{curve:?} at {i}");
                last = v;
            }
        }
    }

    #[test]
    fn ease_out_is_fast_first() {
        // Past the linear line in the first half, so the motion arrives early and settles slowly.
        assert!(ease_out(0.25) > 0.25);
        assert!(ease_out(0.5) > 0.8);
        assert!(ease_out(0.9) - ease_out(0.8) < ease_out(0.2) - ease_out(0.1));
    }

    #[test]
    fn a_hop_starts_and_ends_on_the_ground_and_peaks_in_the_middle() {
        assert_eq!(hop_height(0.0), 0.0);
        assert_eq!(hop_height(1.0), 0.0);
        assert_eq!(hop_height(0.5), 1.0);
        assert!((hop_height(0.25) - hop_height(0.75)).abs() < 1e-6);
        let mut last = 0.0;
        for i in 0..=500 {
            let h = hop_height(i as f32 / 1000.0);
            assert!(h >= last);
            last = h;
        }
    }

    #[test]
    fn the_bounce_makes_its_hops_then_rests() {
        let hop = BOUNCE_HOP.as_secs_f32();
        // Two hops of 0.8 s: peaks at 0.4 s and 1.2 s, on the ground at 0.8 s, done at 1.6 s.
        let (h, done) = bounce_height(0.4, Some(BOUNCE_HOPS));
        assert!((h - 1.0).abs() < 1e-5 && !done);
        let (h, done) = bounce_height(hop, Some(BOUNCE_HOPS));
        assert!(h < 1e-5 && !done);
        let (h, done) = bounce_height(1.5 * hop, Some(BOUNCE_HOPS));
        assert!((h - 1.0).abs() < 1e-5 && !done);
        assert_eq!(bounce_height(2.0 * hop, Some(BOUNCE_HOPS)), (0.0, true));
        assert_eq!(bounce_height(100.0, Some(BOUNCE_HOPS)), (0.0, true));
    }

    #[test]
    fn a_bounce_without_a_count_never_finishes() {
        for secs in [0.0, 1.6, 3.2, 10.0, 1000.0] {
            let (h, done) = bounce_height(secs, None);
            assert!(!done);
            assert!((0.0..=1.0).contains(&h));
        }
        // It repeats: the same height one cycle later.
        let cycle = BOUNCE_HOP.as_secs_f32() * BOUNCE_HOPS as f32;
        assert!((bounce_height(0.3, None).0 - bounce_height(0.3 + cycle, None).0).abs() < 1e-3);
    }

    fn run(spring: &mut Spring, seconds: f32, dt: f32) -> Vec<f32> {
        let mut values = vec![spring.value];
        let steps = (seconds / dt) as usize;
        for _ in 0..steps {
            spring.step(dt);
            values.push(spring.value);
        }
        values
    }

    #[test]
    fn a_spring_arrives_at_its_target_and_settles() {
        let mut s = Spring::new(1.0, 1.6, SPRING_STIFFNESS, SPRING_DAMPING_RATIO);
        run(&mut s, 1.0, 1.0 / 60.0);
        assert!(s.is_settled());
        assert_eq!(s.value, 1.6);
        assert_eq!(s.velocity, 0.0);
    }

    #[test]
    fn a_critically_damped_spring_never_overshoots() {
        let mut s = Spring::new(1.0, 1.6, SPRING_STIFFNESS, 1.0);
        let values = run(&mut s, 1.0, 1.0 / 240.0);
        assert!(values.windows(2).all(|w| w[1] >= w[0] - 1e-6), "monotonic");
        assert!(values.iter().all(|v| *v <= 1.6 + 1e-6));
    }

    #[test]
    fn an_underdamped_spring_overshoots_a_little() {
        let mut s = Spring::new(1.0, 1.6, SPRING_STIFFNESS, 0.4);
        let peak = run(&mut s, 1.0, 1.0 / 240.0)
            .into_iter()
            .fold(0.0f32, f32::max);
        assert!(peak > 1.6);
        // The default stays close to the target.
        let mut s = Spring::new(1.0, 1.6, SPRING_STIFFNESS, SPRING_DAMPING_RATIO);
        let peak = run(&mut s, 1.0, 1.0 / 240.0)
            .into_iter()
            .fold(0.0f32, f32::max);
        assert!(peak < 1.6 + 0.6 * 0.05, "{peak}");
    }

    #[test]
    fn the_step_size_does_not_change_the_result() {
        for zeta in [0.5, 0.85, 1.0] {
            let mut a = Spring::new(0.0, 1.0, 400.0, zeta);
            let mut b = a;
            a.step(0.050);
            b.step(0.025);
            b.step(0.025);
            assert!((a.value - b.value).abs() < 1e-4, "{zeta}");
            assert!((a.velocity - b.velocity).abs() < 1e-3, "{zeta}");
        }
    }

    #[test]
    fn a_retargeted_spring_keeps_its_velocity() {
        let mut s = Spring::new(0.0, 1.0, SPRING_STIFFNESS, 1.0);
        s.step(0.03);
        let (value, velocity) = (s.value, s.velocity);
        assert!(velocity > 0.0);
        s.target = 0.0;
        assert_eq!((s.value, s.velocity), (value, velocity));
        s.step(0.001);
        // It does not reverse at once: the speed carries it a little further.
        assert!(s.value > value);
    }

    #[test]
    fn a_bad_step_changes_nothing() {
        let mut s = Spring::new(0.0, 1.0, SPRING_STIFFNESS, 1.0);
        let before = s;
        for dt in [0.0, -1.0, f32::NAN, f32::INFINITY] {
            s.step(dt);
            assert_eq!(s, before);
        }
    }
}

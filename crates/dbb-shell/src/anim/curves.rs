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
#[cfg(test)]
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
    #[cfg(test)]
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
mod tests;

//! The dock's magnification against the frame limit at its default (`motion.fps_ratio` = half). The hover is the heaviest
//! dock animation: every icon follows the cursor with a spring that `View::retarget` restarts on each mouse move, so a
//! tick never finds the run over while the cursor moves. The dock needs a window, so this runs the same steps on the same
//! pieces as `View::on_frame`: the animator advances on every tick, then the limit decides whether the tick draws.

use dbb_config::{effective_ratio, FpsRatio};

use super::slide_tests::Clock;
use super::*;
use crate::anim::{Anim, AnimId, Animator};

/// The tick period of the owner's 279 Hz display (100 ns).
const P279: i64 = 35_842;
const ICONS: u64 = 6;
const DEVICE: &str = r"\\.\DISPLAY1";

struct Dock<'a> {
    animator: Animator<&'a Clock>,
    limit: FrameLimit,
    /// The ticks that drew.
    drawn: Vec<usize>,
}

impl<'a> Dock<'a> {
    /// A dock on a display of `hz` with the default setting.
    fn new(clock: &'a Clock, hz: u32) -> Self {
        let mut limit = FrameLimit::default();
        limit.set(effective_ratio(FpsRatio::default().get(DEVICE), hz), hz);
        // Each icon has its scale at rest, as the dock's items do once they are laid out.
        let mut animator = Animator::new(clock);
        for i in 0..ICONS {
            animator.start(
                AnimId(i),
                Anim::Spring {
                    from: Some(1.0),
                    to: 1.0,
                    stiffness: crate::anim::curves::SPRING_STIFFNESS,
                    damping_ratio: crate::anim::curves::SPRING_DAMPING_RATIO,
                },
            );
        }
        Self {
            animator,
            limit,
            drawn: Vec::new(),
        }
    }

    /// `View::retarget`: every icon aims at its scale for a cursor at `cursor` (in icons).
    fn aim(&mut self, cursor: f32) {
        for i in 0..ICONS {
            let near = 1.0 - ((i as f32 - cursor).abs() / 2.0).min(1.0);
            self.animator
                .start(AnimId(i), Anim::follow(1.0 + 0.6 * near));
        }
    }

    /// `View::on_frame`: the animator, then the limit. Returns whether the animation goes on.
    fn tick(&mut self, n: usize, period: i64) -> bool {
        let now = (n as f64 * period as f64).round() as i64;
        let running = self.animator.on_frame(now);
        if self.limit.should_draw(now, period, running) {
            self.drawn.push(n);
        }
        running
    }
}

#[test]
fn a_moving_hover_on_279_hz_draws_about_140_frames_a_second_and_ends_at_rest() {
    let clock = Clock::default();
    let mut dock = Dock::new(&clock, 279);
    // One second of a cursor that sweeps the dock, retargeted on every tick (mouse events come faster than ticks).
    let moving = 279;
    for n in 0..moving {
        dock.aim(2.5 + 2.0 * (n as f32 / 40.0).sin());
        assert!(
            dock.tick(n, P279),
            "the hover goes on while the cursor moves"
        );
    }
    let during = dock.drawn.len();
    assert!(
        (136..=142).contains(&during),
        "{during} draws in {moving} ticks (an unlimited dock draws {moving})"
    );
    // The cursor leaves: every icon settles to rest, and the tick that ends the run draws (the clock parks with it).
    dock.aim(-10.0);
    let mut n = moving;
    while dock.tick(n, P279) {
        n += 1;
        assert!(n < moving + 2000, "the spring never settles");
    }
    assert_eq!(dock.drawn.last(), Some(&n), "the rest pose is drawn");
    for i in 0..ICONS {
        let v = dock.animator.value(AnimId(i)).unwrap_or(1.0);
        assert!((v - 1.0).abs() < 1e-3, "icon {i} rests at {v}");
    }
    assert_eq!(clock.0.get(), 0, "the clock is given back");
}

#[test]
fn the_first_frame_of_a_hover_after_a_rest_is_not_delayed() {
    let clock = Clock::default();
    let mut dock = Dock::new(&clock, 279);
    // A long rest (the limit's plan is old), then the cursor enters: the very first tick draws.
    let first = 5 * 279;
    dock.aim(1.0);
    assert!(dock.tick(first, P279));
    assert_eq!(dock.drawn, [first]);
    // And the next draw is at most one limit interval (two ticks at half) after it.
    let mut n = first + 1;
    while dock.drawn.len() < 2 {
        dock.aim(1.5);
        dock.tick(n, P279);
        n += 1;
        assert!(n <= first + 3, "no frame within one interval");
    }
}

#[test]
fn a_60_hz_display_is_not_limited_at_the_default() {
    let clock = Clock::default();
    let mut dock = Dock::new(&clock, 60);
    assert!(dock.limit.is_off(), "half of 60 is below the 60 fps floor");
    let period = 166_667;
    for n in 0..60 {
        dock.aim(2.0 + (n as f32 / 7.0).sin());
        dock.tick(n, period);
    }
    assert_eq!(dock.drawn.len(), 60, "every tick draws");
}

#[test]
fn a_144_hz_display_draws_72_frames_a_second() {
    let clock = Clock::default();
    let mut dock = Dock::new(&clock, 144);
    let period = 69_444;
    for n in 0..144 {
        dock.aim(2.0 + 2.0 * (n as f32 / 20.0).sin());
        dock.tick(n, period);
    }
    // Half of 144 Hz is 72 fps, above the 60 fps floor.
    assert!(
        (70..=74).contains(&dock.drawn.len()),
        "{}",
        dock.drawn.len()
    );
}

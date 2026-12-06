//! Animation core (docs/shell-design.md 9, W10): pure curves, the magnification profile and the
//! [`Animator`] driven by `dbb_win::frame_clock`. The dock (W7a) and the placement slide (W13) are the
//! users; until they land nothing here is called.
#![allow(dead_code)]

mod animator;
mod curves;
mod magnify;

#[allow(unused_imports)] // the users (W7a, W13) import from here
pub use animator::{Anim, AnimId, Animator, ClockControl};
#[allow(unused_imports)]
pub use curves::{
    bounce_height, ease_out, hop_height, Curve, Spring, BOUNCE_HOP, BOUNCE_HOPS, PRESS_DURATION,
    PRESS_SCALE, REORDER_DURATION, SLIDE_DURATION, SPRING_DAMPING_RATIO, SPRING_STIFFNESS,
};
#[allow(unused_imports)]
pub use magnify::{
    Magnify, DEFAULT_MAGNIFICATION, INFLUENCE_PITCHES, MAX_MAGNIFICATION, MIN_MAGNIFICATION,
};

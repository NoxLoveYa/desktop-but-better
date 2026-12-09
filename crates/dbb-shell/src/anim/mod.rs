//! Animation core (docs/shell-design.md 9, W10): pure curves, the magnification profile and the
//! [`Animator`] driven by `dbb_win::frame_clock`.
mod animator;
mod curves;
mod limit;
mod magnify;

pub use animator::{Anim, AnimId, Animator, ClockControl};
pub use curves::{ease_out, Curve, PRESS_DURATION, REORDER_DURATION, SLIDE_DURATION};
pub use limit::FrameLimit;
pub use magnify::{Magnify, MAX_MAGNIFICATION, MIN_MAGNIFICATION};

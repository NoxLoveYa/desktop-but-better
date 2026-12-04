//! The tools that measure DWM's window animations (LB2b-2): the test windows and the thread that
//! drives them, the hook that records their WinEvents, the curve fit, the analysis of screen lines
//! and the probe readers. The measured result lives in `dbb_win::backdrop::anim`.

pub mod anim_actor;
pub mod anim_fit;
pub mod anim_hook;
pub mod anim_trace;
pub mod lines;
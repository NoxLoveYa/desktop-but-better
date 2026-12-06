//! The short fade of the plate that comes up under a control the pointer reaches (or the focus moves to). Pure: the clock
//! comes in as an argument. The popover runs its one-shot timer for it only while a fade lasts, a frame at a time, so a
//! still popover costs nothing.

use super::layout::Target;

/// How long the plate takes to come up, and the time between two frames of it.
pub(super) const FADE_MS: u64 = 110;
pub(super) const FRAME_MS: u32 = 16;

/// The plate under `target` started to come up at `since` (`Clock::ms`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Fade {
    pub target: Target,
    pub since: u64,
}

impl Fade {
    /// The plate's opacity (0.0 to 1.0) at `now`: an ease-out over [`FADE_MS`].
    pub fn opacity(&self, now: u64) -> f32 {
        let t = (now.saturating_sub(self.since) as f32 / FADE_MS as f32).clamp(0.0, 1.0);
        1.0 - (1.0 - t) * (1.0 - t)
    }

    /// The fade is still going at `now`.
    pub fn active(&self, now: u64) -> bool {
        now.saturating_sub(self.since) < FADE_MS
    }
}

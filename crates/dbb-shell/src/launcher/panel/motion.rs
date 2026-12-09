//! The open and close motion of the panel (`docs/start-launcher.md` 8.2.4): open 140 ms, the glass grows from 96 % to
//! 100 % about its top centre and the content fades in; close 90 ms, the content fades out. Pure: the host's frame clock
//! gives the time (`Event::Frame`, QPC in 100 ns units) and paces the frames; this only maps time to a [`Pose`].
//!
//! The glass has no opacity of its own, so a closing glass shrinks a little (to 98 %) while the content fades, instead of
//! vanishing without a trace.
//!
//! A panel that follows the cursor to another monitor plays the close run (`Leaving`), waits for the app to put the window
//! on the other monitor (`Away`, one frame), and plays the open run there ([`Motion::arrive`]).

const TICKS_PER_MS: i64 = 10_000;
const OPEN_TICKS: i64 = 140 * TICKS_PER_MS;
const CLOSE_TICKS: i64 = 90 * TICKS_PER_MS;
/// The glass's size at the start of the open motion, and at the end of the close one.
pub(super) const OPEN_FROM_SCALE: f32 = 0.96;
const CLOSE_TO_SCALE: f32 = 0.98;

/// How the panel is drawn at one instant.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Pose {
    /// Opacity of everything above the glass.
    pub fade: f32,
    /// The glass's size, about its top centre.
    pub scale: f32,
}

impl Pose {
    pub(super) const REST: Pose = Pose {
        fade: 1.0,
        scale: 1.0,
    };
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Opening,
    Rest,
    Closing,
    Gone,
    /// The close run of a move to another monitor.
    Leaving,
    /// The close run of a move ended: the panel is gone from this monitor and not yet on the next.
    Away,
}

#[derive(Debug)]
pub(super) struct Motion {
    animate: bool,
    phase: Phase,
    /// The time of the run's first tick (the run starts when the clock first ticks).
    start: Option<i64>,
    /// How far the run is, 0 to 1.
    t: f32,
    /// How far the run was when it began (a close that takes over from a run out of the monitor goes on from there).
    base: f32,
}

impl Motion {
    /// `animate`: `motion.animations` and Windows' animation effects are on. Off: the panel is there at once.
    pub(super) fn new(animate: bool) -> Self {
        Self {
            animate,
            phase: if animate { Phase::Opening } else { Phase::Rest },
            start: None,
            t: 0.0,
            base: 0.0,
        }
    }

    /// A run is on: the host holds its frame clock.
    pub(super) fn running(&self) -> bool {
        matches!(self.phase, Phase::Opening | Phase::Closing | Phase::Leaving)
    }

    pub(super) fn closing(&self) -> bool {
        matches!(self.phase, Phase::Closing | Phase::Gone)
    }

    /// The panel is on its way to another monitor: it takes no input until it is there.
    pub(super) fn in_transit(&self) -> bool {
        matches!(self.phase, Phase::Leaving | Phase::Away)
    }

    /// The move's close run ended: the panel puts its window on the other monitor and calls [`Motion::arrive`].
    pub(super) fn away(&self) -> bool {
        self.phase == Phase::Away
    }

    /// Starts the run out of this monitor. `false` when there is none to play (animations off): the panel moves at
    /// once. A run already leaving is left alone.
    pub(super) fn leave(&mut self) -> bool {
        if !self.animate {
            return false;
        }
        if !self.in_transit() {
            self.phase = Phase::Leaving;
            self.begin(0.0);
        }
        true
    }

    /// The panel is on the other monitor: the open run plays there (at once with animations off).
    pub(super) fn arrive(&mut self) {
        self.phase = if self.animate {
            Phase::Opening
        } else {
            Phase::Rest
        };
        self.begin(0.0);
    }

    /// A run starts at `from` (0 to 1) when the clock first ticks.
    fn begin(&mut self, from: f32) {
        self.start = None;
        self.t = from;
        self.base = from;
    }

    /// The close run ended: the panel may go.
    pub(super) fn gone(&self) -> bool {
        self.phase == Phase::Gone
    }

    /// Starts the close run. `false` when there is none to play (animations off): the panel closes at once. A run
    /// already closing is left alone. A panel that is leaving for another monitor is already part way through the same
    /// close run: it goes on from there instead of springing back to full.
    pub(super) fn close(&mut self) -> bool {
        if !self.animate {
            self.phase = Phase::Gone;
            return false;
        }
        if !self.closing() {
            let from = if self.in_transit() { self.t } else { 0.0 };
            self.phase = Phase::Closing;
            self.begin(from);
        }
        true
    }

    /// A tick of the frame clock at `now`. `i64::MAX` finishes the run now (no clock could be made). Whether the pose
    /// changed.
    pub(super) fn tick(&mut self, now: i64) -> bool {
        if !self.running() {
            return false;
        }
        let ticks = if self.phase == Phase::Opening {
            OPEN_TICKS
        } else {
            CLOSE_TICKS
        };
        let was = self.phase;
        let t = if now == i64::MAX {
            1.0
        } else {
            let start = *self.start.get_or_insert(now);
            (self.base + now.saturating_sub(start).max(0) as f32 / ticks as f32).min(1.0)
        };
        let moved = t != self.t;
        self.t = t;
        if t >= 1.0 {
            self.phase = match was {
                Phase::Opening => Phase::Rest,
                Phase::Leaving => Phase::Away,
                _ => Phase::Gone,
            };
            self.start = None;
        }
        moved || !self.running()
    }

    pub(super) fn pose(&self) -> Pose {
        match self.phase {
            Phase::Opening => {
                let e = 1.0 - (1.0 - self.t).powi(3);
                Pose {
                    fade: e,
                    scale: OPEN_FROM_SCALE + (1.0 - OPEN_FROM_SCALE) * e,
                }
            }
            Phase::Rest => Pose::REST,
            Phase::Closing | Phase::Gone | Phase::Leaving | Phase::Away => Pose {
                fade: 1.0 - self.t,
                scale: 1.0 - (1.0 - CLOSE_TO_SCALE) * self.t,
            },
        }
    }
}

#[cfg(test)]
mod tests;

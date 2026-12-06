//! The mode of one glass window: option B (the DWM glass, the default) or refraction (our own shader over a live
//! backdrop), and every transition between them (docs/shell-design.md 5.3 and 5.4). Pure: no window, no GPU, no clock
//! of its own. The window gives it the facts ([`Inputs`]) and the instant, and it answers with the [`Action`]s to do, in
//! order; `refraction.rs` does them.
//!
//! ```text
//!            wanted and not fullscreen              first source frame
//!   Dwm  ------------------------------>  Starting  ------------------>  Live
//!    ^   <------------------------------   |    ^   <------------------   |
//!    |   not wanted / failure / no frame    |    |      region resized    |
//!    |                                      v    | not fullscreen         |
//!    +----------------------------------  Paused <-------- fullscreen ----+
//! ```
//!
//! * **Dwm**: the source does not exist. Zero cost, the only mode when `glass.mode` is `dwm`.
//! * **Starting**: the source runs, option B still shows. The first frame hands over to refraction; none within
//!   [`FIRST_FRAME_DEADLINE`] is a failure.
//! * **Live**: refraction shows; the DWM sprites are hidden.
//! * **Paused**: a fullscreen app covers the monitor: option B shows, the source is suspended (no capture, no
//!   thumbnails), and resumes when the app leaves.
//!
//! A failure (no first frame, device lost, capture closed, a source call that errors) shows option B, stops the source and
//! is remembered: nothing starts again until a retry trigger (`retry`: unlock, display change, a system change) or a
//! toggle of the setting.

use std::time::{Duration, Instant};

/// No frame from a started source in this time is a failure (docs/shell-design.md 5.4).
pub const FIRST_FRAME_DEADLINE: Duration = Duration::from_secs(2);

/// While the source's start worker runs (two `DwmFlush`es, the tracker, the capture device, the ring, the session) no
/// frame can come, so [`FIRST_FRAME_DEADLINE`] only starts when it ends ([`Machine::worker_done`]). A worker that never
/// ends is a failure after this long: a slow start at logon is not one.
pub const WORKER_DEADLINE: Duration = Duration::from_secs(10);

/// Why refraction was given up; remembered until a retry trigger.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    /// The source started and delivered nothing for [`FIRST_FRAME_DEADLINE`].
    NoFirstFrame,
    /// The capture item closed: the secure desktop (Win+L, UAC) or the mirror window went away.
    CaptureClosed,
    /// A call on the source failed (start, resume, move).
    SourceError,
}

/// What the window knows. Everything that can make refraction wanted or not.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Inputs {
    /// `glass.mode` is `refraction`.
    pub setting: bool,
    /// The window has at least one glass piece (a top bar without glass has nothing to refract).
    pub has_glass: bool,
    /// "Transparency effects" are on, no high contrast, no energy saver.
    pub env_ok: bool,
    /// A fullscreen app covers the window's monitor.
    pub fullscreen: bool,
    /// The GPU side exists and the monitor is known (a lost device or a warm-up in progress makes it false).
    pub ready: bool,
}

impl Inputs {
    /// Refraction is wanted (a fullscreen app may still pause it).
    pub fn wanted(&self) -> bool {
        self.setting && self.has_glass && self.env_ok && self.ready
    }
}

/// Where the window stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    /// Option B shows; no source exists.
    Dwm,
    /// The source runs and option B still shows.
    Starting {
        /// When the wait for the first frame (or for the start worker) is a failure.
        deadline: Instant,
    },
    /// Refraction shows.
    Live,
    /// A fullscreen app covers the monitor; the source is suspended.
    Paused,
}

/// What the owner does, in the order given.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// Make the source and start it (the window shows option B meanwhile).
    StartSource,
    /// Start capturing again after a fullscreen app left.
    ResumeSource,
    /// The first source frame is here: full glass items, draw, present, then hide the DWM sprites.
    HandOver,
    /// Show the DWM sprites, swap the scene to overlay-only items, draw (and present with `AutoVsync`).
    ShowDwm,
    /// Stop capturing and drop the thumbnails; the source object stays (fullscreen).
    SuspendSource,
    /// Destroy the source: the setting is off, refraction is not possible, or it failed.
    StopSource,
}

/// The mode of one window.
#[derive(Clone, Debug)]
pub struct Machine {
    phase: Phase,
    inputs: Inputs,
    failure: Option<Failure>,
}

impl Default for Machine {
    fn default() -> Self {
        Self {
            phase: Phase::Dwm,
            inputs: Inputs::default(),
            failure: None,
        }
    }
}

impl Machine {
    /// Where the window stands.
    pub fn phase(&self) -> Phase {
        self.phase
    }

    /// The facts the machine last got.
    pub fn inputs(&self) -> Inputs {
        self.inputs
    }

    /// The failure that keeps refraction off until a retry trigger.
    #[cfg(test)]
    pub fn failure(&self) -> Option<Failure> {
        self.failure
    }

    /// Refraction is on screen.
    pub fn is_live(&self) -> bool {
        matches!(self.phase, Phase::Live)
    }

    /// A source exists (running, or suspended).
    pub fn has_source(&self) -> bool {
        !matches!(self.phase, Phase::Dwm)
    }

    /// When the first-frame wait ends; `None` unless a start is waiting for its first frame.
    pub fn deadline(&self) -> Option<Instant> {
        match self.phase {
            Phase::Starting { deadline } => Some(deadline),
            _ => None,
        }
    }

    /// The facts changed (or did not: the same inputs again change nothing). Toggling the setting on is a retry trigger.
    pub fn set_inputs(&mut self, inputs: Inputs, now: Instant) -> Vec<Action> {
        if inputs.setting && !self.inputs.setting {
            self.failure = None;
        }
        self.inputs = inputs;
        self.settle(now)
    }

    /// A retry trigger (unlock, display change, a system change): forget the failure and start again if refraction is
    /// wanted.
    pub fn retry(&mut self, now: Instant) -> Vec<Action> {
        self.failure = None;
        self.settle(now)
    }

    /// The source must be made again (it runs for another monitor): it is stopped, with no failure latched (a
    /// failure that was latched stays), and starts again at once when the inputs still ask for it. B shows meanwhile.
    pub fn restart(&mut self, now: Instant) -> Vec<Action> {
        let mut actions = match self.phase {
            Phase::Dwm => Vec::new(),
            Phase::Live => vec![Action::ShowDwm, Action::StopSource],
            Phase::Starting { .. } | Phase::Paused => vec![Action::StopSource],
        };
        self.phase = Phase::Dwm;
        actions.extend(self.settle(now));
        actions
    }

    /// The source's worker started (or started again) while the window waits for a first frame: the wait is for the
    /// worker, with [`WORKER_DEADLINE`] instead of [`FIRST_FRAME_DEADLINE`].
    pub fn worker_started(&mut self, now: Instant) {
        if let Phase::Starting { deadline } = &mut self.phase {
            *deadline = now + WORKER_DEADLINE;
        }
    }

    /// The worker is done: the source can deliver now, and the first-frame wait runs from here.
    pub fn worker_done(&mut self, now: Instant) {
        if let Phase::Starting { deadline } = &mut self.phase {
            *deadline = now + FIRST_FRAME_DEADLINE;
        }
    }

    /// The first frame of the source arrived.
    pub fn first_frame(&mut self) -> Vec<Action> {
        match self.phase {
            Phase::Starting { .. } => {
                self.phase = Phase::Live;
                vec![Action::HandOver]
            }
            _ => Vec::new(),
        }
    }

    /// The region of the source changed size: the texture the glass reads no longer fits, so refraction hands over again
    /// at the first frame of the new region (option B shows for a few frames).
    pub fn region_resized(&mut self, now: Instant) -> Vec<Action> {
        match self.phase {
            Phase::Live => {
                self.phase = Phase::Starting {
                    deadline: now + FIRST_FRAME_DEADLINE,
                };
                vec![Action::ShowDwm]
            }
            _ => Vec::new(),
        }
    }

    /// Something went wrong with the source. Option B shows, the source is stopped, and nothing restarts it until
    /// [`retry`](Self::retry) or a toggle of the setting.
    pub fn fail(&mut self, failure: Failure) -> Vec<Action> {
        let actions = match self.phase {
            Phase::Dwm => return Vec::new(),
            Phase::Live => vec![Action::ShowDwm, Action::StopSource],
            Phase::Starting { .. } | Phase::Paused => vec![Action::StopSource],
        };
        self.phase = Phase::Dwm;
        self.failure = Some(failure);
        actions
    }

    /// The first-frame deadline may have passed.
    pub fn tick(&mut self, now: Instant) -> Vec<Action> {
        match self.phase {
            Phase::Starting { deadline } if now >= deadline => self.fail(Failure::NoFirstFrame),
            _ => Vec::new(),
        }
    }

    /// Moves toward what the inputs ask for.
    fn settle(&mut self, now: Instant) -> Vec<Action> {
        let (wanted, fullscreen) = (self.inputs.wanted(), self.inputs.fullscreen);
        match self.phase {
            Phase::Dwm if wanted && !fullscreen && self.failure.is_none() => {
                self.phase = Phase::Starting {
                    deadline: now + FIRST_FRAME_DEADLINE,
                };
                vec![Action::StartSource]
            }
            Phase::Starting { .. } if !wanted => {
                self.phase = Phase::Dwm;
                vec![Action::StopSource]
            }
            Phase::Starting { .. } if fullscreen => {
                self.phase = Phase::Paused;
                vec![Action::SuspendSource]
            }
            Phase::Live if !wanted => {
                self.phase = Phase::Dwm;
                vec![Action::ShowDwm, Action::StopSource]
            }
            Phase::Live if fullscreen => {
                self.phase = Phase::Paused;
                vec![Action::ShowDwm, Action::SuspendSource]
            }
            Phase::Paused if !wanted => {
                self.phase = Phase::Dwm;
                vec![Action::StopSource]
            }
            Phase::Paused if !fullscreen => {
                self.phase = Phase::Starting {
                    deadline: now + FIRST_FRAME_DEADLINE,
                };
                vec![Action::ResumeSource]
            }
            _ => Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests;

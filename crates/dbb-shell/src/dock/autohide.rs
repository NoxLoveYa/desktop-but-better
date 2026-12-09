//! `dock.space = autohide` (docs/shell-design.md 4, M3): the dock is not an app bar and hides itself.
//!
//! Not `ABM_SETAUTOHIDEBAREX`: explorer's auto-hide taskbar owns the bottom slot while the guard runs, and the call is
//! never made on an edge we do not own. The dock floats like `overlay` and reveals itself:
//!
//! - it wants to hide only while the foreground window covers it (`cover`, judged by [`dodge`](super::dodge)): windows
//!   behind it, the desktop, Start or a window on the other monitor in focus leave it shown, and a dock that is hidden
//!   comes back [`REVEAL_MS`] after the cover ends (a cover that returns within it, as when apps are switched, changes
//!   nothing);
//! - hidden, it is slid below the monitor's bottom edge ([`placement::slid`](super::placement::slid), the slide of
//!   W13) and takes no input; a topmost [`trigger`](super::trigger) window along the bottom edge of the monitor
//!   (`dock.reveal_zone_px` tall across the dock's span, see [`zone`]) is the only window of ours there;
//! - the cursor entering the trigger (`WM_MOUSEMOVE`, once per entry) reveals it even under a cover; the trigger and
//!   the dock both count as "over";
//! - Start (or search) open on its monitor reveals it, and it stays up while Start is open; when Start closes the rule
//!   below decides again (`Machine::start_open`);
//! - when the foreground covers it, the cursor is neither over the trigger nor the dock, and nothing holds the dock (a
//!   drag of a pinned icon, one of its menus), it hides [`LEAVE_MS`] later (one one-shot timer for all docks). A dock
//!   that nothing covers does not hide.
//!
//! [`Machine`] is the pure rule: it takes what happened (`cover`, `over`, `hold`, the timer, the end of the slide) and
//! answers with an [`Out`]: where the slide goes and what to do with the timer. `ui.rs` does the rest. Nothing wakes up
//! while the dock is hidden and the cursor is elsewhere: the trigger window gets no message then.
//!
//! Not done (macOS reveals for a bouncing icon): the dock does not reveal itself for an app that wants attention or
//! starts; the user's own click is what starts apps, and the dock is revealed then.

use dbb_config::DockSpace;

use crate::bar::Rect;

pub mod notes;
pub mod zone;

pub use zone::{zone, Place, Zone};

/// The cursor left the trigger and the dock: the dock hides this long after (docs/shell-design.md 4).
pub const LEAVE_MS: u32 = 400;

/// A cover that ends brings a hidden dock back only after this long: switching apps or minimising one window with another
/// maximised behind it passes through "nothing covers" for a moment, and the dock must not bounce up and down.
pub const REVEAL_MS: u32 = 150;

/// The slide value of a hidden dock (see `placement::slid`).
pub const HIDDEN: f32 = 1.0;
/// The slide value of a shown dock.
pub const SHOWN: f32 = 0.0;

/// Whether the dock of this mode hides itself.
pub fn enabled(space: DockSpace) -> bool {
    space == DockSpace::Autohide
}

/// Where the dock is on its way.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    /// Below the monitor's edge; takes no input.
    Hidden,
    /// Sliding up.
    Revealing,
    Shown,
    /// Sliding down.
    Hiding,
}

/// What the owner does with the leave timer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Timer {
    /// Nothing changes.
    Keep,
    /// (Re)start the one-shot: [`LEAVE_MS`].
    Arm,
    /// (Re)start the one-shot: [`REVEAL_MS`] (the cover ended; the dock comes back then unless it returns).
    ArmReveal,
    Cancel,
}

/// What the machine asks for after an event.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Out {
    /// Start the slide to this value ([`SHOWN`] or [`HIDDEN`]).
    pub slide: Option<f32>,
    pub timer: Timer,
}

impl Out {
    const NONE: Out = Out {
        slide: None,
        timer: Timer::Keep,
    };
}

/// The rule of one dock.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Machine {
    phase: Phase,
    /// The cursor is over the trigger or the dock.
    over: bool,
    /// Something keeps the dock open: a drag, a menu of the dock.
    held: bool,
    /// The leave timer runs.
    armed: bool,
    /// The foreground window covers the dock ([`dodge::judge`](super::dodge::judge)): without it the dock does not hide.
    cover: bool,
    /// The cover ended while the dock was hidden (or on its way there): `cover` still says covered, and the reveal timer
    /// ([`REVEAL_MS`]) runs. Its end makes the cover end for good; a cover that comes back before cancels it.
    uncovering: bool,
    /// Start (or search) is open on this dock's monitor, or our launcher or the cursor on a game monitor holds the dock up:
    /// it is up whatever covers it.
    start: bool,
    /// What `start` is for, for the log ([`START_REASON`] unless the app says otherwise).
    start_why: &'static str,
}

/// The reason a dock held up by Start gives in the log.
pub const START_REASON: &str = "Start is open on its monitor";

impl Machine {
    /// A dock that starts hidden (a new dock in this mode) or shown (the mode was switched on while it was there: it hides
    /// when something covers it and the cursor is not on it, see [`Machine::settle`]). Covered until told otherwise.
    pub fn new(hidden: bool) -> Self {
        Self {
            phase: if hidden { Phase::Hidden } else { Phase::Shown },
            over: false,
            held: false,
            armed: false,
            cover: true,
            uncovering: false,
            start: false,
            start_why: START_REASON,
        }
    }

    /// The same rule with Start open on the dock's monitor (`start`), for a dock switched into the mode while Start is up.
    pub fn with_start(self, start: bool) -> Self {
        Self { start, ..self }
    }

    /// The same rule with the reason for `start` that the log gives.
    pub fn with_start_why(self, start_why: &'static str) -> Self {
        Self { start_why, ..self }
    }

    /// What holds the dock up for `start`, for the log.
    pub fn set_start_why(&mut self, start_why: &'static str) {
        self.start_why = start_why;
    }

    /// A dock in `hidden` (or shown) with its inputs set, nothing stepped: [`Machine::settle`] decides what it needs.
    pub fn with(hidden: bool, over: bool, held: bool, cover: bool) -> Self {
        Self {
            over,
            held,
            cover,
            ..Self::new(hidden)
        }
    }

    pub fn phase(&self) -> Phase {
        self.phase
    }

    /// Nothing of the dock is on the screen: it takes no input and its refraction source stays paused.
    pub fn is_hidden(&self) -> bool {
        self.phase == Phase::Hidden
    }

    /// The dock is at rest on the screen (not sliding, not hidden): refraction may run.
    pub fn is_settled_shown(&self) -> bool {
        self.phase == Phase::Shown
    }

    fn wants_shown(&self) -> bool {
        self.over || self.held || self.start || !self.cover
    }

    /// The rule after any input has changed.
    fn step(&mut self) -> Out {
        // The cursor, a hold or Start brings the dock up now: the cover that was ending has ended.
        if self.uncovering && (self.over || self.held || self.start) {
            self.uncovering = false;
            self.cover = false;
        }
        let want = self.wants_shown();
        match self.phase {
            Phase::Hidden | Phase::Hiding if want => {
                self.phase = Phase::Revealing;
                self.armed = false;
                Out {
                    slide: Some(SHOWN),
                    timer: Timer::Cancel,
                }
            }
            Phase::Hidden | Phase::Hiding => Out::NONE,
            Phase::Revealing | Phase::Shown if want && self.armed => {
                self.armed = false;
                Out {
                    slide: None,
                    timer: Timer::Cancel,
                }
            }
            Phase::Revealing | Phase::Shown if !want && !self.armed => {
                self.armed = true;
                Out {
                    slide: None,
                    timer: Timer::Arm,
                }
            }
            Phase::Revealing | Phase::Shown => Out::NONE,
        }
    }

    /// After the mode was switched on for a dock that is shown: starts the leave timer when nothing holds it.
    pub fn settle(&mut self) -> Out {
        self.step()
    }

    /// The cursor entered or left the trigger window or the dock window.
    pub fn over(&mut self, over: bool) -> Out {
        self.over = over;
        self.step()
    }

    /// A drag or a menu of the dock began (`true`) or ended.
    pub fn hold(&mut self, held: bool) -> Out {
        self.held = held;
        self.step()
    }

    /// Start opened (`true`) or closed on this dock's monitor. Open: the dock comes up like for a pointer at the edge and
    /// stays while Start is open. Closed: the rule decides again (the leave time starts when the dock is covered and
    /// nothing else holds it).
    pub fn start_open(&mut self, open: bool) -> Out {
        self.start = open;
        self.step()
    }

    /// The foreground window covers the dock (`true`) or no longer does. A cover that begins away from the dock starts the
    /// leave time (the dock hides after it). A cover that ends while the dock is shown cancels the leave time at once; one
    /// that ends while it is hidden (or hiding) brings it back after [`REVEAL_MS`], and a cover that returns before
    /// cancels that.
    pub fn cover(&mut self, cover: bool) -> Out {
        if cover {
            let pending = std::mem::take(&mut self.uncovering);
            self.cover = true;
            let out = self.step();
            return if pending && out.timer == Timer::Keep {
                Out {
                    timer: Timer::Cancel,
                    ..out
                }
            } else {
                out
            };
        }
        if self.cover
            && matches!(self.phase, Phase::Hidden | Phase::Hiding)
            && !self.over
            && !self.held
            && !self.start
        {
            // Already waiting: the timer runs, nothing restarts.
            return if std::mem::replace(&mut self.uncovering, true) {
                Out::NONE
            } else {
                Out {
                    slide: None,
                    timer: Timer::ArmReveal,
                }
            };
        }
        self.uncovering = false;
        self.cover = false;
        self.step()
    }

    /// The timer fired: the reveal time of a cover that ended, or the leave time.
    pub fn timer(&mut self) -> Out {
        if std::mem::take(&mut self.uncovering) {
            self.cover = false;
            return self.step();
        }
        self.armed = false;
        if matches!(self.phase, Phase::Revealing | Phase::Shown) && !self.wants_shown() {
            self.phase = Phase::Hiding;
            return Out {
                slide: Some(HIDDEN),
                timer: Timer::Keep,
            };
        }
        self.step()
    }

    /// The slide ended where it was going (at once when animations are off).
    pub fn done(&mut self) -> Out {
        self.phase = match self.phase {
            Phase::Revealing => Phase::Shown,
            Phase::Hiding => Phase::Hidden,
            other => other,
        };
        self.step()
    }
}

/// Is the dock on `dock_device` the one Start is open on (`start_device`: the monitor Start is on, `None` when it is
/// closed)? Only that monitor's dock reveals; a dock moved by `follow` is judged where it stands.
pub fn start_on_monitor(start_device: Option<&str>, dock_device: &str) -> bool {
    start_device == Some(dock_device)
}

/// The cursor must rest this long on a trigger that has a monitor below it ([`monitor_below`]) before the dock reveals.
pub const DWELL_MS: u32 = 150;

/// Another monitor lies right under the `trigger` span: the cursor passes through the bottom row on its way there, so
/// the reveal waits for a [`DWELL_MS`] dwell instead of the first move.
pub fn monitor_below(trigger: Rect, monitors: &[Rect]) -> bool {
    monitors.iter().any(|m| {
        m.top <= trigger.bottom
            && m.bottom > trigger.bottom
            && m.left < trigger.right
            && m.right > trigger.left
    })
}

#[cfg(test)]
mod tests;

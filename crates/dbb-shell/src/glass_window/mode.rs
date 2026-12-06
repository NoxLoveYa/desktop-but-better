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
    Dwm,
    Starting { deadline: Instant },
    Live,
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
    pub fn phase(&self) -> Phase {
        self.phase
    }

    pub fn inputs(&self) -> Inputs {
        self.inputs
    }

    /// The failure that keeps refraction off until a retry trigger.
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
mod tests {
    use super::*;
    use Action::*;

    fn on() -> Inputs {
        Inputs {
            setting: true,
            has_glass: true,
            env_ok: true,
            fullscreen: false,
            ready: true,
        }
    }

    /// A machine that has started and got its first frame.
    fn live(t0: Instant) -> Machine {
        let mut m = Machine::default();
        m.set_inputs(on(), t0);
        m.first_frame();
        assert!(m.is_live());
        m
    }

    #[test]
    fn option_b_is_the_start_and_with_the_setting_off_nothing_ever_starts() {
        let t0 = Instant::now();
        let mut m = Machine::default();
        assert_eq!(m.phase(), Phase::Dwm);
        assert!(!m.has_source());
        // Everything else on, the setting off: no source.
        for fullscreen in [false, true] {
            let inputs = Inputs {
                setting: false,
                fullscreen,
                ..on()
            };
            assert_eq!(m.set_inputs(inputs, t0), vec![]);
        }
        assert_eq!(
            m.first_frame(),
            vec![],
            "a frame nobody asked for hands nothing over"
        );
        assert_eq!(m.deadline(), None);
    }

    #[test]
    fn switching_on_starts_the_source_and_the_first_frame_hands_over() {
        let t0 = Instant::now();
        let mut m = Machine::default();
        assert_eq!(m.set_inputs(on(), t0), vec![StartSource]);
        assert_eq!(
            m.phase(),
            Phase::Starting {
                deadline: t0 + FIRST_FRAME_DEADLINE
            }
        );
        assert!(
            m.has_source() && !m.is_live(),
            "option B keeps showing until the first frame"
        );
        assert_eq!(m.deadline(), Some(t0 + FIRST_FRAME_DEADLINE));
        assert_eq!(m.first_frame(), vec![HandOver]);
        assert!(m.is_live());
        assert_eq!(m.deadline(), None, "no wait once live");
        assert_eq!(m.first_frame(), vec![], "later frames are not hand-overs");
    }

    #[test]
    fn the_same_inputs_again_change_nothing() {
        let t0 = Instant::now();
        let mut m = live(t0);
        assert_eq!(m.set_inputs(on(), t0), vec![]);
        assert!(m.is_live());
    }

    #[test]
    fn switching_off_stops_the_source_from_every_phase() {
        let t0 = Instant::now();
        let off = Inputs {
            setting: false,
            ..on()
        };

        let mut starting = Machine::default();
        starting.set_inputs(on(), t0);
        assert_eq!(starting.set_inputs(off, t0), vec![StopSource]);
        assert_eq!(
            (starting.phase(), starting.has_source()),
            (Phase::Dwm, false)
        );

        let mut m = live(t0);
        assert_eq!(
            m.set_inputs(off, t0),
            vec![ShowDwm, StopSource],
            "B first, then the source goes"
        );
        assert_eq!(m.phase(), Phase::Dwm);

        let mut paused = live(t0);
        paused.set_inputs(
            Inputs {
                fullscreen: true,
                ..on()
            },
            t0,
        );
        assert_eq!(paused.phase(), Phase::Paused);
        assert_eq!(
            paused.set_inputs(
                Inputs {
                    fullscreen: true,
                    ..off
                },
                t0
            ),
            vec![StopSource],
            "B already shows"
        );
        assert_eq!(paused.phase(), Phase::Dwm);
    }

    #[test]
    fn a_fullscreen_app_pauses_refraction_and_its_end_resumes_it() {
        let t0 = Instant::now();
        let mut m = live(t0);
        let fs = Inputs {
            fullscreen: true,
            ..on()
        };
        assert_eq!(m.set_inputs(fs, t0), vec![ShowDwm, SuspendSource]);
        assert_eq!(m.phase(), Phase::Paused);
        assert!(m.has_source(), "suspended, not destroyed");
        assert_eq!(m.deadline(), None, "a paused source owes no frame");

        let t1 = t0 + Duration::from_secs(60);
        assert_eq!(m.set_inputs(on(), t1), vec![ResumeSource]);
        assert_eq!(
            m.phase(),
            Phase::Starting {
                deadline: t1 + FIRST_FRAME_DEADLINE
            }
        );
        assert_eq!(m.first_frame(), vec![HandOver]);
        assert!(m.is_live());
    }

    #[test]
    fn a_fullscreen_app_during_the_start_pauses_it_without_touching_what_shows() {
        let t0 = Instant::now();
        let mut m = Machine::default();
        m.set_inputs(on(), t0);
        assert_eq!(
            m.set_inputs(
                Inputs {
                    fullscreen: true,
                    ..on()
                },
                t0
            ),
            vec![SuspendSource]
        );
        assert_eq!(m.phase(), Phase::Paused);
    }

    #[test]
    fn setting_on_under_a_fullscreen_app_waits_for_it_to_leave() {
        let t0 = Instant::now();
        let mut m = Machine::default();
        assert_eq!(
            m.set_inputs(
                Inputs {
                    fullscreen: true,
                    ..on()
                },
                t0
            ),
            vec![],
            "no source under a fullscreen app"
        );
        assert!(!m.has_source());
        assert_eq!(m.set_inputs(on(), t0), vec![StartSource]);
    }

    #[test]
    fn transparency_off_high_contrast_and_energy_saver_send_refraction_back_to_b() {
        // They all arrive as `env_ok = false`.
        let t0 = Instant::now();
        let mut m = live(t0);
        let bad = Inputs {
            env_ok: false,
            ..on()
        };
        assert_eq!(m.set_inputs(bad, t0), vec![ShowDwm, StopSource]);
        assert_eq!(m.phase(), Phase::Dwm);
        assert_eq!(
            m.failure(),
            None,
            "an environment is not a failure: it starts again by itself"
        );
        assert_eq!(m.set_inputs(on(), t0), vec![StartSource]);
        // And while it is not ok, a setting that is on does not start anything.
        let mut n = Machine::default();
        assert_eq!(n.set_inputs(bad, t0), vec![]);
        assert!(!n.has_source());
    }

    #[test]
    fn no_glass_or_no_gpu_means_no_source() {
        let t0 = Instant::now();
        for inputs in [
            Inputs {
                has_glass: false,
                ..on()
            },
            Inputs {
                ready: false,
                ..on()
            },
        ] {
            let mut m = Machine::default();
            assert_eq!(m.set_inputs(inputs, t0), vec![]);
            assert!(!m.has_source());
        }
        // A device that is lost while refraction shows: B, source gone; back by itself once the GPU is rebuilt.
        let mut m = live(t0);
        assert_eq!(
            m.set_inputs(
                Inputs {
                    ready: false,
                    ..on()
                },
                t0
            ),
            vec![ShowDwm, StopSource]
        );
        assert_eq!(m.set_inputs(on(), t0), vec![StartSource]);
    }

    #[test]
    fn no_first_frame_in_two_seconds_is_a_failure_that_waits_for_a_retry() {
        let t0 = Instant::now();
        let mut m = Machine::default();
        m.set_inputs(on(), t0);
        assert_eq!(m.tick(t0 + Duration::from_millis(1999)), vec![]);
        assert_eq!(
            m.tick(t0 + FIRST_FRAME_DEADLINE),
            vec![StopSource],
            "B already shows: only the source goes"
        );
        assert_eq!(
            (m.phase(), m.failure()),
            (Phase::Dwm, Some(Failure::NoFirstFrame))
        );
        // Latched: the same inputs, again and again, do not restart it.
        for _ in 0..3 {
            assert_eq!(m.set_inputs(on(), t0 + Duration::from_secs(5)), vec![]);
        }
        // A retry trigger starts it again, with a new deadline.
        let t1 = t0 + Duration::from_secs(30);
        assert_eq!(m.retry(t1), vec![StartSource]);
        assert_eq!(m.deadline(), Some(t1 + FIRST_FRAME_DEADLINE));
        assert_eq!(m.failure(), None);
    }

    #[test]
    fn a_slow_worker_start_is_not_a_missing_first_frame() {
        let t0 = Instant::now();
        let mut m = Machine::default();
        m.set_inputs(on(), t0);
        m.worker_started(t0);
        // Three seconds of worker (a slow logon): no failure.
        let slow = t0 + Duration::from_secs(3);
        assert_eq!(m.tick(slow), vec![]);
        assert_eq!(m.deadline(), Some(t0 + WORKER_DEADLINE));
        // The worker ends: the two seconds start now.
        m.worker_done(slow);
        assert_eq!(m.deadline(), Some(slow + FIRST_FRAME_DEADLINE));
        assert_eq!(m.tick(slow + Duration::from_millis(1999)), vec![]);
        assert_eq!(m.tick(slow + FIRST_FRAME_DEADLINE), vec![StopSource]);
        assert_eq!(m.failure(), Some(Failure::NoFirstFrame));
    }

    #[test]
    fn a_worker_that_never_ends_fails_after_the_worker_limit() {
        let t0 = Instant::now();
        let mut m = Machine::default();
        m.set_inputs(on(), t0);
        m.worker_started(t0);
        assert_eq!(
            m.tick(t0 + WORKER_DEADLINE - Duration::from_millis(1)),
            vec![]
        );
        assert_eq!(m.tick(t0 + WORKER_DEADLINE), vec![StopSource]);
        assert_eq!(m.failure(), Some(Failure::NoFirstFrame));
    }

    #[test]
    fn the_worker_calls_change_nothing_outside_a_start() {
        let t0 = Instant::now();
        let mut m = live(t0);
        m.worker_started(t0);
        m.worker_done(t0);
        assert!(m.is_live());
        assert_eq!(m.deadline(), None);
        let mut d = Machine::default();
        d.worker_started(t0);
        d.worker_done(t0);
        assert_eq!(d.phase(), Phase::Dwm);
    }

    #[test]
    fn a_restart_stops_the_source_without_a_failure_and_starts_it_again_at_once() {
        let t0 = Instant::now();
        let mut m = live(t0);
        assert_eq!(m.restart(t0), vec![ShowDwm, StopSource, StartSource]);
        assert_eq!(m.failure(), None, "another monitor is not a failure");
        assert_eq!(
            m.phase(),
            Phase::Starting {
                deadline: t0 + FIRST_FRAME_DEADLINE
            }
        );

        // From a start, a pause and no source at all.
        assert_eq!(m.restart(t0), vec![StopSource, StartSource]);
        let mut paused = live(t0);
        paused.set_inputs(
            Inputs {
                fullscreen: true,
                ..on()
            },
            t0,
        );
        assert_eq!(
            paused.restart(t0),
            vec![StopSource],
            "paused: nothing starts under a fullscreen app"
        );
        assert_eq!(paused.phase(), Phase::Dwm);
        assert_eq!(
            paused.set_inputs(on(), t0),
            vec![StartSource],
            "and its end starts it for the new monitor"
        );
        assert_eq!(Machine::default().restart(t0), vec![]);

        // A failure that was latched stays latched.
        let mut failed = live(t0);
        failed.fail(Failure::SourceError);
        assert_eq!(failed.restart(t0), vec![]);
        assert_eq!(failed.failure(), Some(Failure::SourceError));
    }

    #[test]
    fn a_frame_in_time_cancels_the_deadline() {
        let t0 = Instant::now();
        let mut m = Machine::default();
        m.set_inputs(on(), t0);
        m.first_frame();
        assert_eq!(
            m.tick(t0 + Duration::from_secs(60)),
            vec![],
            "a live window owes no frames"
        );
        assert!(m.is_live());
    }

    #[test]
    fn a_capture_that_closes_while_live_shows_b_and_waits_for_a_retry() {
        let t0 = Instant::now();
        let mut m = live(t0);
        assert_eq!(m.fail(Failure::CaptureClosed), vec![ShowDwm, StopSource]);
        assert_eq!(
            (m.phase(), m.failure()),
            (Phase::Dwm, Some(Failure::CaptureClosed))
        );
        assert_eq!(m.set_inputs(on(), t0), vec![], "latched");
        // Unlock, display change, a system change: one trigger.
        assert_eq!(m.retry(t0 + Duration::from_secs(9)), vec![StartSource]);
    }

    #[test]
    fn a_failure_while_starting_or_paused_only_stops_the_source() {
        let t0 = Instant::now();
        let mut m = Machine::default();
        m.set_inputs(on(), t0);
        assert_eq!(m.fail(Failure::SourceError), vec![StopSource]);

        let mut p = live(t0);
        p.set_inputs(
            Inputs {
                fullscreen: true,
                ..on()
            },
            t0,
        );
        assert_eq!(p.fail(Failure::SourceError), vec![StopSource]);
        assert!(!p.has_source());
    }

    #[test]
    fn a_failure_with_no_source_is_ignored() {
        let mut m = Machine::default();
        assert_eq!(m.fail(Failure::CaptureClosed), vec![]);
        assert_eq!(
            m.failure(),
            None,
            "a stale report does not block a later start"
        );
    }

    #[test]
    fn toggling_the_setting_is_a_retry_trigger() {
        let t0 = Instant::now();
        let mut m = Machine::default();
        m.set_inputs(on(), t0);
        m.fail(Failure::CaptureClosed);
        let off = Inputs {
            setting: false,
            ..on()
        };
        assert_eq!(m.set_inputs(off, t0), vec![]);
        assert_eq!(
            m.failure(),
            Some(Failure::CaptureClosed),
            "off alone forgets nothing"
        );
        assert_eq!(
            m.set_inputs(on(), t0),
            vec![StartSource],
            "the toggle back on is the retry"
        );
        assert_eq!(m.failure(), None);
    }

    #[test]
    fn a_retry_with_nothing_wanted_or_already_running_does_nothing() {
        let t0 = Instant::now();
        let mut m = Machine::default();
        assert_eq!(m.retry(t0), vec![]);
        let mut live = live(t0);
        assert_eq!(live.retry(t0), vec![], "running sources are left alone");
        assert!(live.is_live());
    }

    #[test]
    fn a_resized_region_hands_over_again_at_its_first_frame() {
        let t0 = Instant::now();
        let mut m = live(t0);
        let t1 = t0 + Duration::from_secs(3);
        assert_eq!(m.region_resized(t1), vec![ShowDwm]);
        assert_eq!(
            m.phase(),
            Phase::Starting {
                deadline: t1 + FIRST_FRAME_DEADLINE
            }
        );
        assert_eq!(m.first_frame(), vec![HandOver]);
        // Not live: nothing to take back.
        let mut d = Machine::default();
        assert_eq!(d.region_resized(t1), vec![]);
    }

    // Popups (menus, popovers): a window that is not shown is "paused" (`refraction::paused`), so it arrives here as
    // `fullscreen: true`.

    /// A popup window that is not on the screen.
    fn off_screen() -> Inputs {
        Inputs {
            fullscreen: true,
            ..on()
        }
    }

    #[test]
    fn a_popup_makes_no_source_until_it_is_shown_then_shows_b_until_its_first_frame() {
        let t0 = Instant::now();
        let mut m = Machine::default();
        // Made and drawn once (its overlay), not shown: nothing starts.
        assert_eq!(m.set_inputs(off_screen(), t0), vec![]);
        assert!(!m.has_source());
        // `show_popup`: the source starts, option B is what shows.
        assert_eq!(m.set_inputs(on(), t0), vec![StartSource]);
        assert!(
            m.has_source() && !m.is_live(),
            "the popup is on screen in option B"
        );
        assert_eq!(m.deadline(), Some(t0 + FIRST_FRAME_DEADLINE));
        // The first frame swaps to refraction.
        assert_eq!(m.first_frame(), vec![HandOver]);
        assert!(m.is_live());
    }

    #[test]
    fn a_popup_closed_before_its_first_frame_leaves_nothing_waiting() {
        let t0 = Instant::now();
        let mut m = Machine::default();
        m.set_inputs(on(), t0);
        // A submenu level hidden again before its frame came: suspended with no deadline (no timer stays armed).
        assert_eq!(m.set_inputs(off_screen(), t0), vec![SuspendSource]);
        assert_eq!(m.deadline(), None);
        assert_eq!(
            m.tick(t0 + Duration::from_secs(60)),
            vec![],
            "a hidden popup owes no frame and never fails for one"
        );
        assert_eq!(m.failure(), None);
        // Shown again: the session resumes and the first-frame wait starts over.
        let t1 = t0 + Duration::from_secs(61);
        assert_eq!(m.set_inputs(on(), t1), vec![ResumeSource]);
        assert_eq!(m.deadline(), Some(t1 + FIRST_FRAME_DEADLINE));
        // The popup itself closing is the window's drop, which stops the source whatever the phase; the machine's part is
        // that `StopSource` is the only way out of Starting, so a source is never left without an owner.
        assert_eq!(
            m.set_inputs(
                Inputs {
                    setting: false,
                    ..off_screen()
                },
                t1
            ),
            vec![StopSource]
        );
        assert!(!m.has_source());
    }

    #[test]
    fn a_pinned_popup_hidden_by_a_fullscreen_app_pauses_and_its_return_resumes() {
        let t0 = Instant::now();
        let mut m = live(t0);
        assert_eq!(
            m.set_inputs(off_screen(), t0),
            vec![ShowDwm, SuspendSource],
            "hidden: B for the frame in between, source paused"
        );
        assert!(m.has_source() && m.deadline().is_none());
        let t1 = t0 + Duration::from_secs(30);
        assert_eq!(m.set_inputs(on(), t1), vec![ResumeSource]);
        assert_eq!(m.first_frame(), vec![HandOver]);
        assert!(m.is_live());
    }

    #[test]
    fn switching_twenty_times_leaves_no_source_behind() {
        // Every start has exactly one stop: the count of sources alive never goes above one or stays after the last off.
        let t0 = Instant::now();
        let mut m = Machine::default();
        let mut alive = 0i32;
        let mut run = |actions: Vec<Action>| {
            for a in actions {
                match a {
                    StartSource => alive += 1,
                    StopSource => alive -= 1,
                    _ => {}
                }
                assert!((0..=1).contains(&alive), "{alive} sources after {a:?}");
            }
        };
        for i in 0..20 {
            run(m.set_inputs(on(), t0));
            if i % 3 == 0 {
                run(m.first_frame());
            }
            if i % 4 == 0 {
                run(m.set_inputs(
                    Inputs {
                        fullscreen: true,
                        ..on()
                    },
                    t0,
                ));
            }
            if i % 5 == 0 {
                run(m.fail(Failure::SourceError));
                run(m.retry(t0));
            }
            run(m.set_inputs(
                Inputs {
                    setting: false,
                    ..on()
                },
                t0,
            ));
            assert!(!m.has_source(), "after the switch {i} off");
        }
        assert_eq!(alive, 0);
    }
}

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
//!   W13) and takes no input; a 1 px topmost [`trigger`](super::trigger) window along the bottom edge of the monitor
//!   is the only window of ours there;
//! - the cursor entering the trigger (`WM_MOUSEMOVE`, once per entry) reveals it even under a cover; the trigger and
//!   the dock both count as "over";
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
}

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
        }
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
        self.over || self.held || !self.cover
    }

    /// The rule after any input has changed.
    fn step(&mut self) -> Out {
        // The cursor or a hold brings the dock up now: the cover that was ending has ended.
        if self.uncovering && (self.over || self.held) {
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

/// The trigger: 1 px high along the bottom edge of `monitor`, as wide as the glass at rest (`glass_w`) and centred on
/// the dock window `window` (at rest; the window is wider: magnification headroom and film), clamped to the monitor.
/// The bottom row under the glass takes no clicks of the windows below it.
pub fn trigger_rect(window: Rect, glass_w: i32, monitor: Rect) -> Rect {
    let left = (window.left + window.right - glass_w).div_euclid(2);
    Rect {
        left: left.max(monitor.left),
        top: monitor.bottom - 1,
        right: (left + glass_w).min(monitor.right),
        bottom: monitor.bottom,
    }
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
mod tests {
    use super::*;

    fn r(l: i32, t: i32, rr: i32, b: i32) -> Rect {
        Rect {
            left: l,
            top: t,
            right: rr,
            bottom: b,
        }
    }

    const REVEAL: Out = Out {
        slide: Some(SHOWN),
        timer: Timer::Cancel,
    };
    const ARM: Out = Out {
        slide: None,
        timer: Timer::Arm,
    };
    const CANCEL: Out = Out {
        slide: None,
        timer: Timer::Cancel,
    };
    const ARM_REVEAL: Out = Out {
        slide: None,
        timer: Timer::ArmReveal,
    };

    #[test]
    fn a_hidden_dock_stays_put_until_the_cursor_is_on_the_trigger() {
        let mut m = Machine::new(true);
        assert!(m.is_hidden());
        assert_eq!(m.over(false), Out::NONE, "nothing wakes it");
        assert_eq!(m.hold(false), Out::NONE);
        assert_eq!(m.over(true), REVEAL);
        assert_eq!(m.phase(), Phase::Revealing);
        assert!(!m.is_hidden() && !m.is_settled_shown());
    }

    #[test]
    fn reveal_then_leave_arms_the_timer_and_the_timer_hides() {
        let mut m = Machine::new(true);
        m.over(true);
        assert_eq!(
            m.done(),
            Out::NONE,
            "the cursor is still there: shown, no timer"
        );
        assert!(m.is_settled_shown());
        assert_eq!(m.over(false), ARM);
        assert_eq!(m.over(false), Out::NONE, "armed once");
        assert_eq!(
            m.timer(),
            Out {
                slide: Some(HIDDEN),
                timer: Timer::Keep
            }
        );
        assert_eq!(m.phase(), Phase::Hiding);
        assert_eq!(m.done(), Out::NONE);
        assert!(m.is_hidden());
    }

    #[test]
    fn coming_back_before_the_timer_cancels_it() {
        let mut m = Machine::new(true);
        m.over(true);
        m.done();
        assert_eq!(m.over(false), ARM);
        assert_eq!(m.over(true), CANCEL);
        assert_eq!(m.over(true), Out::NONE);
        // A timer that fires anyway (it was already queued) finds the cursor there: nothing hides.
        assert_eq!(m.timer(), Out::NONE);
        assert_eq!(m.phase(), Phase::Shown);
    }

    #[test]
    fn coming_back_while_it_hides_turns_it_around() {
        let mut m = Machine::new(false);
        assert_eq!(m.settle(), ARM);
        assert_eq!(m.timer().slide, Some(HIDDEN));
        assert_eq!(m.phase(), Phase::Hiding);
        assert_eq!(m.over(true), REVEAL, "back up from where it is");
        assert_eq!(m.phase(), Phase::Revealing);
        assert_eq!(m.done(), Out::NONE);
        assert!(m.is_settled_shown());
    }

    #[test]
    fn leaving_during_the_reveal_arms_the_timer_at_once() {
        let mut m = Machine::new(true);
        m.over(true);
        assert_eq!(
            m.over(false),
            ARM,
            "still sliding up: the leave time counts already"
        );
        assert_eq!(m.done(), Out::NONE, "armed already");
        assert!(m.is_settled_shown());
        assert_eq!(m.timer().slide, Some(HIDDEN));
    }

    #[test]
    fn a_drag_or_a_menu_holds_the_dock_open_when_the_cursor_is_away() {
        let mut m = Machine::new(true);
        m.over(true);
        m.done();
        assert_eq!(m.hold(true), Out::NONE);
        assert_eq!(m.over(false), Out::NONE, "held: no timer");
        assert_eq!(
            m.hold(false),
            ARM,
            "the hold ends away from the dock: the leave time starts then"
        );
        // A hold that begins while the timer runs cancels it.
        assert_eq!(m.hold(true), CANCEL);
        assert_eq!(
            m.timer(),
            Out::NONE,
            "a late timer does not hide a held dock"
        );
        assert!(m.is_settled_shown());
    }

    #[test]
    fn a_hold_ending_over_the_dock_starts_nothing() {
        let mut m = Machine::new(true);
        m.over(true);
        m.done();
        m.hold(true);
        assert_eq!(m.hold(false), Out::NONE, "the cursor is over the dock");
    }

    #[test]
    fn a_dock_switched_into_the_mode_hides_unless_the_cursor_is_on_it() {
        let mut away = Machine::new(false);
        assert_eq!(away.settle(), ARM);
        let mut on = Machine::new(false);
        on.over(true);
        assert_eq!(on.settle(), Out::NONE, "over it, nothing to do");
        let mut held = Machine::new(false);
        held.hold(true);
        assert_eq!(held.settle(), Out::NONE);
    }

    #[test]
    fn a_hold_on_a_hidden_dock_reveals_it() {
        let mut m = Machine::new(true);
        assert_eq!(m.hold(true), REVEAL);
    }

    #[test]
    fn done_means_the_phase_that_was_running() {
        let mut m = Machine::new(false);
        assert_eq!(m.done(), ARM, "nothing was sliding; the rule still holds");
        assert_eq!(m.phase(), Phase::Shown);
    }

    #[test]
    fn only_autohide_hides() {
        assert!(enabled(DockSpace::Autohide));
        assert!(!enabled(DockSpace::Reserve) && !enabled(DockSpace::Overlay));
    }

    #[test]
    fn the_trigger_is_one_pixel_along_the_monitor_bottom_as_wide_as_the_glass_at_rest() {
        let monitor = r(-2560, 0, 0, 1440);
        // The window (600 wide) is wider than the glass (400): the trigger is the glass, centred.
        assert_eq!(
            trigger_rect(r(-1500, 1300, -900, 1440), 400, monitor),
            r(-1400, 1439, -1000, 1440)
        );
        // A glass wider than the monitor is clamped to it.
        assert_eq!(
            trigger_rect(r(-3000, 1300, 100, 1440), 3000, monitor),
            r(-2560, 1439, 0, 1440)
        );
    }

    #[test]
    fn a_monitor_under_the_trigger_makes_the_reveal_wait_for_a_dwell() {
        let own = r(0, 0, 2560, 1440);
        let trigger = r(1000, 1439, 1400, 1440);
        // Alone, or with neighbours beside or above: first move reveals.
        assert!(!monitor_below(trigger, &[own]));
        assert!(!monitor_below(
            trigger,
            &[
                own,
                r(2560, 0, 5120, 1440),
                r(-2560, 0, 0, 1440),
                r(0, -1080, 2560, 0)
            ]
        ));
        // A monitor under the span (touching the edge, wider or offset) makes it a pass-through edge.
        assert!(monitor_below(trigger, &[own, r(0, 1440, 2560, 2520)]));
        assert!(monitor_below(trigger, &[own, r(1300, 1440, 3860, 2520)]));
        // Below the span only: the cursor cannot slip into it from here.
        assert!(!monitor_below(trigger, &[own, r(1400, 1440, 3960, 2520)]));
        assert!(
            !monitor_below(trigger, &[own, r(0, 1500, 2560, 2520)]),
            "a gap: not reachable"
        );
    }

    #[test]
    fn a_dock_switched_to_autohide_with_the_cursor_away_gets_the_leave_timer() {
        // Replaying the inputs (what `sync_autohide` did before) drops the `Arm` of the first call.
        let mut m = Machine::new(false);
        assert_eq!(m.over(false), ARM);
        assert_eq!(m.hold(false), Out::NONE);
        assert_eq!(m.settle(), Out::NONE, "the machine thinks the timer runs");
        // Setting the inputs without stepping and settling asks for it once.
        let mut m = Machine::with(false, false, false, true);
        assert_eq!(m.settle(), ARM);
        let mut over = Machine::with(false, true, false, true);
        assert_eq!(over.settle(), Out::NONE);
        let mut held = Machine::with(false, false, true, true);
        assert_eq!(held.settle(), Out::NONE);
    }

    // --- the cover rule (dock::dodge) ---------------------------------------------------------------------------

    #[test]
    fn a_dock_that_nothing_covers_never_hides() {
        // Switched into the mode with nothing in front of it: no timer.
        let mut m = Machine::with(false, false, false, false);
        assert_eq!(m.settle(), Out::NONE);
        // The cursor coming and going changes nothing: the dock is not on its way out.
        assert_eq!(m.over(true), Out::NONE);
        assert_eq!(m.over(false), Out::NONE);
        assert_eq!(m.hold(true), Out::NONE);
        assert_eq!(m.hold(false), Out::NONE);
        assert_eq!(m.timer(), Out::NONE);
        assert!(m.is_settled_shown());
    }

    #[test]
    fn a_cover_that_begins_away_from_the_dock_hides_it_after_the_leave_time() {
        let mut m = Machine::with(false, false, false, false);
        m.settle();
        assert_eq!(m.cover(true), ARM);
        assert_eq!(m.cover(true), Out::NONE, "armed once");
        assert_eq!(
            m.timer(),
            Out {
                slide: Some(HIDDEN),
                timer: Timer::Keep
            }
        );
        assert_eq!(m.done(), Out::NONE);
        assert!(m.is_hidden());
    }

    #[test]
    fn a_cover_that_begins_with_the_cursor_on_the_dock_waits_for_it_to_leave() {
        let mut m = Machine::with(false, true, false, false);
        m.settle();
        assert_eq!(m.cover(true), Out::NONE, "the cursor is on the dock");
        assert_eq!(m.over(false), ARM);
        assert_eq!(m.timer().slide, Some(HIDDEN));
    }

    #[test]
    fn a_cover_that_ends_while_the_dock_is_hidden_brings_it_back_after_the_reveal_time() {
        let mut m = Machine::new(true);
        assert_eq!(
            m.cover(false),
            ARM_REVEAL,
            "the focus moved to the desktop or to a window that misses the dock"
        );
        assert!(m.is_hidden(), "not yet");
        assert_eq!(m.cover(false), Out::NONE, "waiting once");
        assert_eq!(m.timer(), REVEAL);
        assert_eq!(m.done(), Out::NONE);
        assert!(m.is_settled_shown());
        // And it stays when the cursor has nothing to do with it.
        assert_eq!(m.over(false), Out::NONE);
        assert_eq!(m.timer(), Out::NONE);
    }

    #[test]
    fn a_cover_that_ends_while_it_hides_turns_it_around_and_while_the_timer_runs_cancels_it() {
        let mut m = Machine::with(false, false, false, true);
        assert_eq!(m.settle(), ARM);
        assert_eq!(m.cover(false), CANCEL, "the leave time was running");
        assert_eq!(m.timer(), Out::NONE, "a late timer does not hide it");
        let mut hiding = Machine::with(false, false, false, true);
        hiding.settle();
        hiding.timer();
        assert_eq!(hiding.phase(), Phase::Hiding);
        assert_eq!(hiding.cover(false), ARM_REVEAL);
        assert_eq!(hiding.timer(), REVEAL);
    }

    #[test]
    fn switching_between_two_covering_apps_does_not_bring_the_dock_up() {
        // Alt+Tab: the foreground goes app A -> (nothing for a moment) -> app B; both are maximised.
        let mut m = Machine::new(true);
        assert_eq!(m.cover(false), ARM_REVEAL);
        assert_eq!(
            m.cover(true),
            CANCEL,
            "app B covers again before the reveal time: nothing happened"
        );
        assert!(m.is_hidden());
        assert_eq!(
            m.timer(),
            Out::NONE,
            "a timer that was queued anyway finds the cover back"
        );
        assert!(m.is_hidden());
        // Same while it is sliding down.
        let mut hiding = Machine::with(false, false, false, true);
        hiding.settle();
        hiding.timer();
        assert_eq!(hiding.cover(false), ARM_REVEAL);
        assert_eq!(hiding.cover(true), CANCEL);
        assert_eq!(hiding.done(), Out::NONE);
        assert!(hiding.is_hidden());
    }

    #[test]
    fn minimising_an_app_with_another_covering_one_behind_does_not_reveal_but_the_last_one_does() {
        let mut m = Machine::new(true);
        // A is minimised (Clear), B comes to the front (covers): no reveal.
        assert_eq!(m.cover(false), ARM_REVEAL);
        assert_eq!(m.cover(true), CANCEL);
        assert!(m.is_hidden());
        // B is minimised and nothing else is there: the dock comes back after the reveal time.
        assert_eq!(m.cover(false), ARM_REVEAL);
        assert_eq!(m.timer(), REVEAL);
        assert_eq!(m.phase(), Phase::Revealing);
        assert_eq!(m.done(), Out::NONE);
        assert!(m.is_settled_shown());
    }

    #[test]
    fn the_cursor_on_the_trigger_or_a_hold_does_not_wait_for_the_reveal_time() {
        let mut m = Machine::new(true);
        m.cover(false);
        assert_eq!(
            m.over(true),
            REVEAL,
            "the cursor reveals at once and ends the wait"
        );
        m.done();
        // The cover that ended meanwhile stays ended: leaving the dock arms nothing.
        assert_eq!(m.over(false), Out::NONE);
        assert_eq!(m.timer(), Out::NONE);
        assert!(m.is_settled_shown());
        // A cursor already on the trigger when the cover ends: no wait.
        let mut on = Machine::new(true);
        on.over(true);
        on.done();
        assert_eq!(on.cover(false), Out::NONE);
        // A hold ends the wait too.
        let mut held = Machine::new(true);
        held.cover(false);
        assert_eq!(held.hold(true), REVEAL);
    }

    #[test]
    fn a_cover_that_ends_while_the_dock_is_shown_acts_at_once() {
        let mut m = Machine::with(false, false, false, true);
        assert_eq!(m.settle(), ARM);
        assert_eq!(
            m.cover(false),
            CANCEL,
            "no reveal to wait for: the leave time just stops"
        );
        assert_eq!(
            m.cover(true),
            ARM,
            "and starts again when the cover returns"
        );
    }

    #[test]
    fn a_dock_revealed_by_the_edge_under_a_cover_hides_again_after_the_leave_time() {
        let mut m = Machine::new(true);
        assert_eq!(m.over(true), REVEAL, "the cursor touched the bottom edge");
        m.done();
        assert_eq!(m.cover(true), Out::NONE, "still covered, still hovered");
        assert_eq!(m.over(false), ARM);
        assert_eq!(m.timer().slide, Some(HIDDEN));
    }

    #[test]
    fn a_dock_revealed_by_the_edge_stays_when_the_cover_ended_meanwhile() {
        let mut m = Machine::new(true);
        m.over(true);
        m.done();
        assert_eq!(m.cover(false), Out::NONE);
        assert_eq!(
            m.over(false),
            Out::NONE,
            "the rule says show: no leave time"
        );
        assert_eq!(m.timer(), Out::NONE);
        assert!(m.is_settled_shown());
        // The cover comes back while the cursor is away: it hides after the leave time.
        assert_eq!(m.cover(true), ARM);
    }

    #[test]
    fn a_menu_or_a_drag_holds_the_dock_under_a_cover_and_the_cover_ending_changes_nothing_then() {
        let mut m = Machine::new(true);
        m.over(true);
        m.done();
        m.hold(true);
        m.over(false);
        assert_eq!(m.cover(true), Out::NONE);
        assert_eq!(m.cover(false), Out::NONE);
        assert_eq!(m.cover(true), Out::NONE);
        assert_eq!(
            m.hold(false),
            ARM,
            "the hold ends away from the dock under a cover"
        );
    }
}

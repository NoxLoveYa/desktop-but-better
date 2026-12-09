//! One monitor's part of a judging, pure: what was read (the windows, the panel and the mouse) and the monitor's state in,
//! the verdict, the reach, the rule's input and the step out. The app (`app::summon`) and the chain tests
//! (`panel_tests`) both call [`judge_monitor`], so a test cannot drift from what the app does.

use super::judge::is_on;
use super::summon::Input;
use super::{Candidate, Facts, Focus, FullscreenState, Reach, Reading, Source, Step};
use crate::bar::Rect;
use crate::monitors::MonitorDesc;

/// What judging one monitor found.
#[derive(Clone, Copy, Debug)]
pub struct Judged {
    /// The window that makes the monitor fullscreen (`None`: none does).
    pub by: Option<(Candidate, Source)>,
    pub reach: Reach,
    pub input: Input,
    pub step: Step,
    /// The bars of the monitor were up for a summon before this judging.
    pub was_summoned: bool,
    /// The window the monitor remembered as its fullscreen one before this judging ([`FullscreenState::game`]).
    pub known: Option<isize>,
}

impl FullscreenState {
    /// The window last judged fullscreen on this monitor, if it is still the front window there.
    pub fn game(&self) -> Option<isize> {
        self.game
    }

    /// After a verdict `by`: the window that made the monitor fullscreen is remembered; with no verdict the memory is kept
    /// only while that window is still the monitor's front window (`front`), so a shell surface over the game does not
    /// make the monitor forget it, and a window that closed or went behind another one is forgotten. So is a remembered
    /// window that has the foreground (`focus`) on this monitor (`monitor`) and does not cover it: a window that has the
    /// focus and is short is not a game that gave a pixel back (that happens only without the focus), it was resized.
    fn remember(
        &mut self,
        by: Option<(Candidate, Source)>,
        front: Option<Candidate>,
        focus: Focus,
        monitor: Rect,
    ) {
        let short_with_focus = match focus {
            Focus::App(c) => Some(c.hwnd) == self.game && is_on(c.frame, monitor),
            _ => false,
        };
        match by {
            Some((c, _)) => self.game = Some(c.hwnd),
            None if short_with_focus || front.map(|c| c.hwnd) != self.game => self.game = None,
            None => {}
        }
    }
}

/// Judges the monitor `index` (`m`, with its `state`) of `reading` against the panel and the mouse in `facts`: the verdict
/// (with the memory of the window that was fullscreen), the reach of the app, and the step of the rule.
pub fn judge_monitor(
    reading: &Reading,
    index: usize,
    m: &MonitorDesc,
    state: &mut FullscreenState,
    facts: &Facts,
) -> Judged {
    let known = state.game();
    let by = reading.judge_one(index, m, known);
    state.remember(by, reading.front(index), reading.focus(), m.rect);
    let reach = Reach::of(by.map(|(_, s)| s), reading.focus());
    let input = facts.input(reach, m.rect, reading.start() == Some(m.handle));
    let was_summoned = state.summoned();
    let step = state.observe_panel(input);
    Judged {
        by,
        reach,
        input,
        step,
        was_summoned,
        known,
    }
}

//! The launcher over a fullscreen app in the app (docs/shell-design.md 4.4, `fullscreen::summon`): what is read of the
//! panel and the mouse for each judging, and what follows the summon (the mouse hook, the auto-hiding docks).

use std::collections::HashMap;

use super::App;
use crate::bar::Rect;
use crate::fullscreen::{self, mouse, FullscreenState};
use crate::monitors::MonitorDesc;

/// The monitor under the screen point `at`.
fn monitor_under(monitors: &[MonitorDesc], at: (i32, i32)) -> Option<&MonitorDesc> {
    monitors.iter().find(|m| mouse::contains(m.rect, at))
}

/// The monitor whose bars the launcher holds up now.
fn summoned_monitor<'a>(
    monitors: &'a [MonitorDesc],
    states: &HashMap<String, FullscreenState>,
) -> Option<&'a MonitorDesc> {
    monitors
        .iter()
        .find(|m| states.get(&m.device).is_some_and(FullscreenState::summoned))
}

impl App {
    /// The panel and the mouse as one judging reads them. The panel's close and the last click are taken (once); a close
    /// keeps the bars only when the mouse hook is there to end it.
    pub(super) fn summon_facts(&self) -> fullscreen::Facts {
        fullscreen::Facts {
            open: self.launcher.is_open(),
            closed: crate::launcher::summon::take_closed().map(|keep| keep && mouse::active()),
            cursor: dbb_win::input::cursor_pos(),
            // A click on one of our windows is the user's use of the bars; any other ends a summon.
            press_away: mouse::take_press().filter(|&(x, y)| !mouse::ours_at(x, y)),
        }
    }

    /// After a judging: the one mouse hook exists while the panel is open or a summon is active and is aimed at the
    /// monitor the cursor is on, and the auto-hiding dock of the monitor Start or the summon holds up is revealed (the
    /// others go back to their own rule).
    pub(super) fn sync_summon(&mut self, start: Option<isize>) {
        let summoned = summoned_monitor(&self.monitors, &self.fullscreen);
        let wanted = mouse::wanted(self.launcher.is_open(), summoned.is_some());
        let aim: Option<Rect> = wanted
            .then(|| {
                dbb_win::input::cursor_pos()
                    .and_then(|at| monitor_under(&self.monitors, at))
                    .or_else(|| self.monitors.first())
                    .map(|m| m.rect)
            })
            .flatten();
        mouse::sync(aim);
        // The panel follows the cursor to another monitor (it only moves when the monitor differs from its own).
        if let Some(at) = dbb_win::input::cursor_pos().filter(|_| wanted) {
            self.launcher.follow_cursor(at);
        }
        let held = start
            .and_then(|h| self.monitors.iter().find(|m| m.handle == h))
            .or(summoned)
            .map(|m| m.device.as_str());
        self.dock_ui.start_on(&mut self.docks, held);
        // The reveal began a slide: the refraction source of that dock pauses for it.
        self.sync_follow_after_slide();
    }
}

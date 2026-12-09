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

/// The panel and the mouse as one judging reads them. `closed`: how the panel closed since the last judging (`Some(keep)`).
/// `hook_active`: the mouse hook runs. `press`: the last button press since the last judging. `ours_at`: a window of ours
/// is at a screen point. A close keeps the bars only when the hook is there to end the summon; a click on one of our own
/// windows is the user's use of the bars, any other click ends a summon.
fn facts(
    open: bool,
    closed: Option<bool>,
    hook_active: bool,
    cursor: Option<(i32, i32)>,
    press: Option<(i32, i32)>,
    ours_at: impl Fn(i32, i32) -> bool,
) -> fullscreen::Facts {
    fullscreen::Facts {
        open,
        closed: closed.map(|keep| keep && hook_active),
        cursor,
        press_away: press.filter(|&(x, y)| !ours_at(x, y)),
    }
}

/// The rectangle the mouse hook is aimed at: the monitor of the list under the cursor, else the monitor the system puts
/// the cursor on (`nearest`: the cursor is on one the list does not hold, with `--only-monitor` or a list that is stale).
/// Aiming anywhere else would make the hook call the UI at every move. `None`: the cursor cannot be read (or the system
/// knows no monitor there); the hook keeps its aim.
fn aim(
    monitors: &[MonitorDesc],
    cursor: Option<(i32, i32)>,
    nearest: impl FnOnce((i32, i32)) -> Option<Rect>,
) -> Option<Rect> {
    let at = cursor?;
    monitor_under(monitors, at)
        .map(|m| m.rect)
        .or_else(|| nearest(at))
}

/// Does the panel have to be told the cursor is on `here`? Not when the last telling was about the same monitor: the panel
/// is on its way there or is there. `sent` is what it was last told.
fn follow_due(sent: &mut Option<Rect>, here: Rect) -> bool {
    if *sent == Some(here) {
        return false;
    }
    *sent = Some(here);
    true
}

impl App {
    /// The panel and the mouse as one judging reads them (`facts`). The panel's close and the last click are taken
    /// (once).
    pub(super) fn summon_facts(&self) -> fullscreen::Facts {
        facts(
            self.launcher.is_open(),
            crate::launcher::summon::take_closed(),
            mouse::active(),
            dbb_win::input::cursor_pos(),
            mouse::take_press(),
            mouse::ours_at,
        )
    }

    /// After a judging: the one mouse hook exists while the panel is open or a summon is active and is aimed at the
    /// monitor the cursor is on, the open panel follows the cursor to another monitor, and the auto-hiding dock of the
    /// monitor Start or the summon holds up is revealed (the others go back to their own rule). `cursor`: the one the
    /// judging read.
    pub(super) fn sync_summon(&mut self, start: Option<isize>, cursor: Option<(i32, i32)>) {
        let summoned = summoned_monitor(&self.monitors, &self.fullscreen);
        let open = self.launcher.is_open();
        let wanted = mouse::wanted(open, summoned.is_some());
        if wanted {
            let here = aim(&self.monitors, cursor, |(x, y)| {
                crate::popup::screen::monitor_rect_at(x, y)
            });
            // An unreadable cursor leaves the hook as it is.
            if let Some(here) = here {
                mouse::sync(Some(here));
                if let (true, Some(at)) = (open, cursor) {
                    // The panel moves only when the cursor is on another monitor than the last one it was told.
                    if follow_due(&mut self.follow_sent, here) {
                        self.launcher.follow_cursor(at);
                    }
                }
            }
        } else {
            mouse::sync(None);
            self.follow_sent = None;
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

#[cfg(test)]
mod tests;

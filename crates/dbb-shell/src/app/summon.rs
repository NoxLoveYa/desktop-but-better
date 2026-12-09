//! The launcher over a fullscreen app in the app (docs/shell-design.md 4.4, `fullscreen::summon`): what is read of the
//! panel and the mouse for each judging, and what follows the summon (the mouse hook, the auto-hiding docks).

use std::collections::HashMap;
use std::time::Instant;

use super::App;
use crate::bar::Rect;
use crate::fullscreen::{self, mouse, FullscreenState, Move, Step};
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

/// What one judging of all monitors found, for [`App::judge_fullscreen_with`].
#[derive(Default)]
struct Round {
    /// A monitor's restore delay starts: the timer must be armed.
    start_timer: bool,
    /// The z-order of the bars must be applied again.
    hide: bool,
    /// A monitor's front window is a fullscreen app without the foreground: the cursor entering or leaving that monitor
    /// matters (`mouse::wanted`).
    watching: bool,
    /// The bars that come or go with a summon move (`bars_anim`); every other change is instant.
    moves: Vec<(String, Move)>,
}

impl Round {
    /// What `step` of the monitor `m` (whose bars were up for a summon: `was_summoned`) asks of the app.
    fn react(
        &mut self,
        step: Step,
        state: &mut FullscreenState,
        m: &MonitorDesc,
        by: Option<(fullscreen::Candidate, fullscreen::Source)>,
        was_summoned: bool,
        at: Instant,
    ) {
        match step {
            Step::Hide => {
                log::info!(
                    "fullscreen app on {}: bars drop out of topmost{}",
                    m.device,
                    fullscreen::describe_verdict(by)
                );
                if was_summoned {
                    self.moves.push((m.device.clone(), Move::Out));
                }
                self.hide = true;
            }
            Step::Restore => {
                if state.hovering() {
                    log::info!(
                        "the cursor is on {}, whose fullscreen app is not in front: bars topmost at once",
                        m.device
                    );
                } else {
                    log::info!(
                        "{} opened on {}: bars topmost at once",
                        if state.summoned() {
                            "the launcher"
                        } else {
                            "Start"
                        },
                        m.device
                    );
                }
                if state.summoned() {
                    self.moves.push((m.device.clone(), Move::In));
                }
                self.hide = true;
            }
            Step::StartRestore => {
                // This monitor's delay runs from now, whatever the others' timers were doing.
                state.arm(at);
                self.start_timer = true;
            }
            _ => {}
        }
    }
}

impl App {
    /// Judges every monitor again by its own front window (`fullscreen::Reading::judge_by`) and moves its state. `true`: the
    /// z-order of the bars must be applied again: a monitor got a fullscreen app (its bars drop out of topmost), or Start,
    /// the launcher or the cursor brought a monitor's bars back at once. A monitor that lost its app otherwise waits for the
    /// restore timer.
    pub(super) fn judge_fullscreen_with(&mut self, reading: &fullscreen::Reading) -> bool {
        let by = reading.judge_by(&self.monitors);
        let now: Vec<bool> = by.iter().map(Option::is_some).collect();
        // The Alt+Tab hook is off while a fullscreen app is in front (unless `switcher.in_fullscreen`).
        self.feed_switcher(&now);
        // The admin helper's automatic update waits while a fullscreen app is in front (its UAC prompt would pull it out).
        crate::apps::admin::fullscreen_changed(now.contains(&true));
        let at = Instant::now();
        let facts = self.summon_facts();
        let mut round = Round::default();
        let mut notes = Vec::new();
        for (i, (m, by)) in self.monitors.iter().zip(by).enumerate() {
            let state = self.fullscreen.entry(m.device.clone()).or_default();
            let reach = fullscreen::Reach::of(by.map(|(_, s)| s), reading.focus_kept());
            round.watching |= reach.unfocused();
            let start_here = reading.start() == Some(m.handle);
            let was_summoned = state.summoned();
            let input = facts.input(reach, m.rect, start_here);
            // Start, our launcher open, or the cursor on a monitor whose game is not in front: its bars come back over the
            // game at once, no restore delay (`fullscreen::summon`).
            let step = state.observe_panel(input);
            round.react(step, state, m, by, was_summoned, at);
            if facts.open {
                notes.push(format!(
                    "{}: {}, reach {reach:?}, here {}, summon {}, bars {}",
                    m.device,
                    reading.describe(i),
                    input.here,
                    state.describe_summon(),
                    if state.hidden() { "down" } else { "up" }
                ));
            }
        }
        self.note_panel_judging(notes.join("; "));
        self.note_bar_moves(round.moves);
        if round.start_timer {
            self.arm_restore_timer(at);
        }
        // The mouse hook and the auto-hiding docks follow Start and the summon.
        self.sync_summon(reading.start(), facts.cursor, round.watching);
        round.hide
    }

    /// Says once what the judging found while the panel is open (nothing while it is closed; the next open says it
    /// again): the monitor, the focus and front window it read, `reach`, `here` and the summon, so a summon that does
    /// not come can be traced to the window it read.
    fn note_panel_judging(&mut self, note: String) {
        if note != self.summon_note {
            if !note.is_empty() {
                log::info!("launcher open, judged: {note}");
            }
            self.summon_note = note;
        }
    }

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
    /// `watching`: a monitor's front window is a fullscreen app that is not the foreground window.
    fn sync_summon(&mut self, start: Option<isize>, cursor: Option<(i32, i32)>, watching: bool) {
        let summoned = summoned_monitor(&self.monitors, &self.fullscreen);
        let open = self.launcher.is_open();
        let wanted = mouse::wanted(open, summoned.is_some(), watching);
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

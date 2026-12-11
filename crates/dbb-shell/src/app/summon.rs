//! The launcher over a fullscreen app in the app (docs/shell-design.md 4.4, `fullscreen::summon`): what is read of the
//! panel and the mouse for each judging, and what follows the summon (the mouse hook, the auto-hiding docks). The verdict
//! and the step of each monitor are `fullscreen::judge_monitor`; this file reads the world around it and acts on the result.

use std::collections::HashMap;
use std::time::Instant;

use super::App;
use crate::bar::Rect;
use crate::fullscreen::{self, mouse, FullscreenState, Judged, Move, Step};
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

/// The devices whose bars are out of topmost behind a fullscreen app. A monitor whose bars the launcher or the cursor
/// holds up over the game is not one of them (`FullscreenState::hidden` is `false` while summoned): its bars are on
/// screen, so the stats gate counts them as visible.
pub(super) fn hidden_devices(states: &HashMap<String, FullscreenState>) -> Vec<String> {
    states
        .iter()
        .filter(|(_, s)| s.hidden())
        .map(|(device, _)| device.clone())
        .collect()
}

/// The panel and the mouse as one judging reads them. `closed`: how the panel closed since the last judging (`Some(keep)`).
/// `hook_active`, `hook_failed`: the mouse hook runs, or could not be installed. `press`: the last button press since the
/// last judging. `ours_at`: a window of ours is at a screen point. A close keeps the bars only when the hook is there to
/// end the summon; a click on one of our own windows is the user's use of the bars, any other click ends a summon.
fn facts(
    open: bool,
    closed: Option<bool>,
    hook_active: bool,
    hook_failed: bool,
    cursor: Option<(i32, i32)>,
    press: Option<(i32, i32)>,
    ours_at: impl Fn(i32, i32) -> bool,
) -> fullscreen::Facts {
    fullscreen::Facts {
        open,
        closed: closed.map(|keep| keep && hook_active),
        cursor,
        press_away: press.filter(|&(x, y)| !ours_at(x, y)),
        hook_failed,
    }
}

/// Does the judging close the open panel: a button went down away from our windows while it was open. The panel holds no
/// mouse capture, so such a press never reaches it.
fn press_away_closes_panel(facts: &fullscreen::Facts) -> bool {
    facts.open && facts.press_away.is_some()
}

/// How old (ms) a crossing the mouse hook saw may be to still beat what `GetCursorPos` says: the hook sees a move before
/// the cursor position reflects it, and the UI that it wakes may read the place the cursor left. Older than this, the UI's
/// own read is the fresher one.
const CROSSING_FRESH_MS: u32 = 100;

/// The cursor for a judging: `read` (`GetCursorPos`), or the place `crossed` where the hook saw the cursor cross out of the
/// aimed monitor when that was at most [`CROSSING_FRESH_MS`] ago (`(place, age in ms)`) and is on a monitor of the list.
/// The hook's point comes before Windows clamps the cursor: pushing into a screen edge with nothing beyond it can give a
/// point outside every monitor, and taking it would end a hover or summon the cursor is still part of.
fn pick_cursor(
    monitors: &[MonitorDesc],
    read: Option<(i32, i32)>,
    crossed: Option<((i32, i32), u32)>,
) -> Option<(i32, i32)> {
    match crossed {
        Some((at, age)) if age <= CROSSING_FRESH_MS && monitor_under(monitors, at).is_some() => {
            Some(at)
        }
        _ => read,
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

/// The monitor the panel is on while it is open (`sent`: where it was opened or last told to be). `None`: it is closed,
/// or `sent` is no monitor of the list.
fn open_panel_monitor(
    monitors: &[MonitorDesc],
    open: bool,
    sent: Option<Rect>,
) -> Option<&MonitorDesc> {
    let sent = sent.filter(|_| open)?;
    monitors.iter().find(|m| m.rect == sent)
}

/// The log reason for the dock held up because the launcher panel is open on its monitor.
const PANEL_REASON: &str = "the launcher is open";

/// The monitor whose auto-hiding dock is held revealed, with the reason for the log: the one Windows' Start is open on,
/// else the one the open panel is on, else the one the summon holds (`summon`: its device and reason).
fn held_dock<'a>(
    start: Option<&'a MonitorDesc>,
    panel: Option<&'a MonitorDesc>,
    summon: Option<(&'a str, &'static str)>,
) -> Option<(&'a str, &'static str)> {
    start
        .map(|m| (m.device.as_str(), crate::dock::autohide::START_REASON))
        .or_else(|| panel.map(|m| (m.device.as_str(), PANEL_REASON)))
        .or(summon)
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
    /// A monitor's focus reading is transient (`Reach::Unsure`): `watching` stays as it was.
    transient: bool,
    /// The bars that come or go with a summon move (`bars_anim`); every other change is instant.
    moves: Vec<(String, Move)>,
}

impl Round {
    /// Whether the mouse hook is kept for a game that is not in front: what this judging found, except that a transient
    /// reading leaves it as it was (`previous`), so Alt+Tab neither starts nor stops the hook.
    fn watching(&self, previous: bool) -> bool {
        self.watching || (self.transient && previous)
    }

    /// What the judging `j` of the monitor `m` asks of the app.
    fn react(&mut self, j: &Judged, state: &mut FullscreenState, m: &MonitorDesc, at: Instant) {
        self.watching |= j.reach.unfocused();
        self.transient |= j.reach == fullscreen::Reach::Unsure;
        match j.step {
            Step::Hide => {
                log::info!(
                    "fullscreen app on {}: bars drop out of topmost{}",
                    m.device,
                    fullscreen::describe_verdict(j.by)
                );
                if j.was_summoned {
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

/// One monitor's line of the "launcher open, judged" log: what was read, the remembered window, whether the slack of a
/// pixel or two was used, and where the summon and the bars stand.
fn describe_judged(
    m: &MonitorDesc,
    reading: &fullscreen::Reading,
    index: usize,
    j: &Judged,
    state: &FullscreenState,
) -> String {
    let known = j
        .known
        .map_or_else(|| "none".to_string(), |h| format!("{h:#x}"));
    let slack = matches!(j.by, Some((_, fullscreen::Source::FrontNear)));
    format!(
        "{}: {}, reach {:?}, remembered {known}, slack used {slack}, here {}, summon {}, bars {}",
        m.device,
        reading.describe(index),
        j.reach,
        j.input.here,
        state.describe_summon(),
        if state.hidden() { "down" } else { "up" }
    )
}

impl App {
    /// Judges every monitor again by its own front window (`fullscreen::judge_monitor`) and moves its state. `true`: the
    /// z-order of the bars must be applied again: a monitor got a fullscreen app (its bars drop out of topmost), or Start,
    /// the launcher or the cursor brought a monitor's bars back at once. A monitor that lost its app otherwise waits for the
    /// restore timer.
    pub(super) fn judge_fullscreen_with(&mut self, reading: &fullscreen::Reading) -> bool {
        let facts = self.summon_facts();
        // The mouse hook, which runs while the panel is open, saw a press away from our windows: a topmost overlay of
        // another program that never takes the foreground leaves nothing else to close the panel. A press on a window that
        // does take it has closed the panel already (`Mode::on_lost`): `close_away` does nothing for a panel that is not
        // open. The hook sees the press before the window under it takes the foreground, so this close never gives the
        // foreground back to the window the user had (a game): their click decides.
        if press_away_closes_panel(&facts) {
            self.launcher.close_away();
        }
        let judged: Vec<Judged> = self
            .monitors
            .iter()
            .enumerate()
            .map(|(i, m)| {
                let state = self.fullscreen.entry(m.device.clone()).or_default();
                fullscreen::judge_monitor(reading, i, m, state, &facts)
            })
            .collect();
        let now: Vec<bool> = judged.iter().map(|j| j.by.is_some()).collect();
        // The Alt+Tab hook is off while a fullscreen app is in front (unless `switcher.in_fullscreen`).
        self.feed_switcher(&now);
        // The admin helper's automatic update waits while a fullscreen app is in front (its UAC prompt would pull it out).
        crate::apps::admin::fullscreen_changed(now.contains(&true));
        let at = Instant::now();
        let mut round = Round::default();
        let mut notes = Vec::new();
        for (i, (m, j)) in self.monitors.iter().zip(&judged).enumerate() {
            let state = self.fullscreen.entry(m.device.clone()).or_default();
            // Start, our launcher open, or the cursor on a monitor whose game is not in front: its bars come back over the
            // game at once, no restore delay (`fullscreen::summon`).
            round.react(j, state, m, at);
            if facts.open {
                notes.push(describe_judged(m, reading, i, j, state));
            }
        }
        let watching = round.watching(self.watching);
        self.watching = watching;
        self.note_panel_judging(notes.join("; "));
        self.note_bar_moves(round.moves);
        if round.start_timer {
            self.arm_restore_timer(at);
        }
        // The mouse hook and the auto-hiding docks follow Start and the summon.
        self.sync_summon(reading.start(), facts.cursor, watching);
        round.hide
    }

    /// The window last judged fullscreen on each monitor, in the order of the list (`fullscreen::evaluate`).
    pub(super) fn known_games(&self) -> Vec<Option<isize>> {
        self.monitors
            .iter()
            .map(|m| {
                self.fullscreen
                    .get(&m.device)
                    .and_then(FullscreenState::game)
            })
            .collect()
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
    /// (once), and so is the crossing the mouse hook saw: the cursor of the judging is the fresher of it and the read.
    pub(super) fn summon_facts(&self) -> fullscreen::Facts {
        facts(
            self.launcher.is_open(),
            crate::launcher::summon::take_closed(),
            mouse::active(),
            mouse::failed(),
            pick_cursor(
                &self.monitors,
                dbb_win::input::cursor_pos(),
                mouse::take_crossing(),
            ),
            mouse::take_press(),
            mouse::ours_at,
        )
    }

    /// After a judging: the one mouse hook exists while the panel is open or a summon is active and is aimed at the
    /// monitor the cursor is on, the open panel follows the cursor to another monitor, and the auto-hiding dock of the
    /// monitor Start, the open panel or the summon holds up is revealed (the others go back to their own rule). `cursor`:
    /// the one the judging read.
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
        // Start's monitor first (its reason is Start), then the open panel's monitor, then the summoned one.
        let start_monitor = start.and_then(|h| self.monitors.iter().find(|m| m.handle == h));
        // `follow_sent` is where the panel is, or is on its way to (it is set at the open and at each follow).
        let panel_monitor = open_panel_monitor(&self.monitors, open, self.follow_sent);
        let summon = summoned.and_then(|m| {
            self.fullscreen
                .get(&m.device)
                .map(|s| (m.device.as_str(), s.summon_reason()))
        });
        let held = held_dock(start_monitor, panel_monitor, summon);
        self.dock_ui.start_on(&mut self.docks, held);
        // The reveal began a slide: the refraction source of that dock pauses for it.
        self.sync_follow_after_slide();
    }
}

#[cfg(test)]
mod tests;

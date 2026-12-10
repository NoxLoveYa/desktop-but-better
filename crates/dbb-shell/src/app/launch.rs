//! The Start launcher in the app (`docs/start-launcher.md` 2.9, 11.5 L12): the keyboard hook's commands, the Start clicks,
//! the launcher's data and its one timer. The launcher (`crate::launcher`) holds the data and the panel; this file only
//! carries its messages. Nothing polls: every input is a message, a setting that changed or the one deadline.

use std::time::{Duration, Instant};

use dbb_launcher::winkey::Cmd;
use dbb_win::backdrop::Rect;

use super::switch::now_tick;
use super::App;
use crate::apps::hook::last_input_tick;
use crate::apps::pending::input_after_click;
use crate::apps::Delta;
use crate::launcher::windows::SysEnv;
use crate::launcher::AppRequest;
use crate::monitors::MonitorDesc;
use crate::msgs::{self, TIMER_LAUNCHER};
use crate::popup;
use crate::switcher::hook;

/// The `wParam` of a `WM_APP_LAUNCHER_DATA` that says the environment changed (`WM_SETTINGCHANGE "Environment"`).
pub(super) const LAUNCHER_ENV_CHANGED: usize = 1;

/// The monitor that holds the screen point `(x, y)`: its rectangle.
fn monitor_rect_at(monitors: &[MonitorDesc], x: i32, y: i32) -> Option<Rect> {
    monitors
        .iter()
        .find(|m| x >= m.rect.left && x < m.rect.right && y >= m.rect.top && y < m.rect.bottom)
        .map(|m| m.rect)
}

/// The monitor the panel is on after it may have moved: the one holding `moved` (a point on the monitor it went to,
/// `launcher::summon::take_moved`), else `current`.
fn monitor_after_move(
    monitors: &[MonitorDesc],
    current: Option<Rect>,
    moved: Option<(i32, i32)>,
) -> Option<Rect> {
    moved
        .and_then(|(x, y)| monitor_rect_at(monitors, x, y))
        .or(current)
}

/// The milliseconds of the one-shot timer for a deadline at `at`: the time left rounded up (the timer never fires before
/// the deadline), at least 1.
fn timer_ms(at: Instant, now: Instant) -> u32 {
    let left: Duration = at.saturating_duration_since(now);
    u32::try_from(left.as_millis() + 1).unwrap_or(u32::MAX)
}

/// What the app does with a command of the hook's Win key machine.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    /// Nothing to do (a `Close` with no panel open).
    Idle,
    /// Give the keys the hook held for open `seq` back: no panel will take them.
    Flush(u32),
    /// Toggle the panel for open `seq`. `flush`: it was open, so the toggle closes it and no panel takes the foreground
    /// and flushes what the hook held.
    Toggle { seq: u32, flush: bool },
    /// Close the panel.
    Close,
}

/// The step for `cmd`. `quitting`: the UI is ending. `wanted`: `launcher.enabled && launcher.win_key`. `open`: the panel
/// is open. The hook's `Open` is acknowledged before this, whatever the answer.
fn plan_command(cmd: Cmd, quitting: bool, wanted: bool, open: bool) -> Step {
    match cmd {
        // Turned off since the hook posted, or the UI is ending: the keys it held go to the window they were meant for.
        Cmd::Open { seq, .. } if quitting || !wanted => Step::Flush(seq),
        Cmd::Open { seq, .. } => Step::Toggle { seq, flush: open },
        Cmd::Close { .. } if open => Step::Close,
        Cmd::Close { .. } => Step::Idle,
    }
}

/// What a Start click does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Click {
    /// The UI is ending: nothing.
    Ignore,
    /// Toggle the panel.
    Panel,
    /// The launcher was turned off since the click posted: what the click meant before it (Windows' Start).
    WindowsStart,
}

fn plan_click(quitting: bool, enabled: bool) -> Click {
    if quitting {
        Click::Ignore
    } else if enabled {
        Click::Panel
    } else {
        Click::WindowsStart
    }
}

/// What the app does with an [`AppRequest`] of the launcher.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Reaction {
    Ignore,
    /// Open Windows' own Start on the panel's monitor.
    WindowsStart,
    /// Open the panel again on its monitor, to show the refusal.
    Reopen,
    /// Open the panel again with the failed `>line` in the field and the note under it (§3.2.4).
    ReopenRun,
    /// The run failed but the user went on: one `info` line and nothing on screen.
    LogRun,
}

/// Whether the user typed or moved the mouse after the tick `since` (the Enter that started a run).
fn input_since(since: u32) -> bool {
    last_input_tick().is_some_and(|last| input_after_click(last, since))
}

/// `input_after`: whether the user gave input after a tick (`input_since`; a test gives its own).
fn plan_request(
    request: &AppRequest,
    quitting: bool,
    enabled: bool,
    input_after: fn(u32) -> bool,
) -> Reaction {
    match request {
        _ if quitting => Reaction::Ignore,
        AppRequest::WindowsStart => Reaction::WindowsStart,
        // Turned off meanwhile: no panel opens for a refusal.
        AppRequest::PowerRefused(_) if enabled => Reaction::Reopen,
        AppRequest::PowerRefused(_) => Reaction::Ignore,
        AppRequest::RunFailed { .. } if !enabled => Reaction::Ignore,
        // The panel comes back only for a user who has not moved on: it would take the foreground from their work.
        AppRequest::RunFailed { tick, .. } if input_after(*tick) => Reaction::LogRun,
        AppRequest::RunFailed { .. } => Reaction::ReopenRun,
    }
}

impl App {
    /// `launcher.enabled && launcher.win_key`: the Win key machine may open the panel.
    fn launcher_keys_wanted(&self) -> bool {
        self.settings.launcher.enabled && self.settings.launcher.win_key
    }

    /// `WM_APP_LAUNCHER`: a command of the keyboard hook's Win key machine. An `Open` is acknowledged first (the hook gives
    /// up on one the UI does not take) and toggles the panel on the cursor's monitor; a `Close` closes it.
    pub(super) fn on_launcher(&mut self, wparam: usize, lparam: isize) {
        let (cmd, tick) = hook::decode_launcher(wparam, lparam);
        if let Cmd::Open { seq, .. } = cmd {
            hook::ack_launcher(seq);
        }
        let open = self.launcher.is_open();
        match plan_command(cmd, self.quitting, self.launcher_keys_wanted(), open) {
            Step::Idle => {}
            Step::Flush(seq) => {
                log::info!(
                    "launcher: open {seq} while the launcher is off or the UI is quitting: the keys go back"
                );
                hook::flush_typeahead(seq, false);
            }
            Step::Toggle { seq, flush } => {
                self.show_launcher(None, Some(seq), true, Some(now_tick().wrapping_sub(tick)));
                if flush {
                    // No panel of this open has the foreground: the keys must not reach a fullscreen app.
                    hook::flush_typeahead(seq, false);
                }
            }
            Step::Close => {
                self.launcher.close();
                self.arm_launcher_timer();
            }
        }
    }

    /// `WM_APP_LAUNCHER_START`: a click on the top bar's Windows glyph or the dock's Start item (`wParam` 1: the clicked
    /// bar's monitor centre is in `lParam`). Opens the panel on that monitor, or closes it.
    pub(super) fn on_launcher_start(&mut self, wparam: usize, lparam: isize) {
        let at = msgs::decode_launcher_start(wparam, lparam)
            .and_then(|(x, y)| monitor_rect_at(&self.monitors, x, y));
        match plan_click(self.quitting, self.settings.launcher.enabled) {
            Click::Ignore => {}
            Click::Panel => self.show_launcher(at, None, true, None),
            Click::WindowsStart => crate::top_bar::open_windows_start(at),
        }
    }

    /// Opens the panel on the monitor `at` (the cursor's when `None`), or closes it when `toggle` and it is open. `seq`:
    /// the hook's open number (the type-ahead). `win_up_ms`: how long ago the Win key came up (the trace's zero).
    fn show_launcher(
        &mut self,
        at: Option<Rect>,
        seq: Option<u32>,
        toggle: bool,
        win_up_ms: Option<u32>,
    ) {
        let opening = !self.launcher.is_open();
        let point = at
            .map(|r| ((r.left + r.right) / 2, (r.top + r.bottom) / 2))
            .or_else(dbb_win::input::cursor_pos);
        // The monitor the panel is on, for the footer's "Windows Start" (`AppRequest::WindowsStart`).
        let monitor = at.or_else(|| point.and_then(|(x, y)| monitor_rect_at(&self.monitors, x, y)));
        if opening {
            crate::trace::launcher::begin(win_up_ms);
            // A dock preview left open would stay over the panel's monitor with nothing to end it.
            self.dock_ui.hover_close(&mut self.docks);
            self.launcher_monitor = monitor;
            // The cursor is on the monitor the panel opens on, or the panel opens where it was asked to: nothing to tell.
            self.follow_sent = monitor;
            // What the panel before this open left runs first (it would clear what is fed next), then the open
            // windows are taken from the model: the panel's first paint has them.
            self.launcher.sync_panel();
            self.feed_launcher();
        }
        let (x, y) = point.unwrap_or((0, 0));
        let ctx = popup::Context {
            look: self.popup_look(popup::Anchor::Point { x, y }),
            host: &self.host,
        };
        let result = if toggle {
            self.launcher.toggle(&ctx, &self.settings, monitor, seq)
        } else {
            self.launcher.open(&ctx, &self.settings, monitor, seq)
        };
        if let Err(e) = result {
            log::warn!("launcher: the panel did not open: {e}");
            if opening {
                // No panel will close: the timeline of this open ends here, so no later popup is counted in it.
                crate::trace::launcher::end();
            }
        } else if opening && self.launcher.is_open() {
            crate::trace::launcher::event("the popup was opened (the open call returned)");
        }
        self.arm_launcher_timer();
    }

    /// `WM_APP_LAUNCHER_DATA`: a worker or the panel left something for the launcher. In this order: the mailbox is taken,
    /// the panel's work runs and an open panel is handed the data (`sync_panel`), then the requests for the app.
    pub(super) fn on_launcher_data(&mut self, wparam: usize) {
        if wparam == LAUNCHER_ENV_CHANGED {
            // PATH or `App Paths` may differ: the program names of `>` are read again at the next `>`.
            self.launcher.environment_changed();
        }
        // The kill mode's listing and the run words come with this: the programs are named from the model again.
        if self.launcher.on_data() && self.launcher.is_open() {
            self.feed_launcher();
        }
        self.hand_panel_data();
        self.arm_launcher_timer();
    }

    /// Gives the launcher the open windows and the owners of the running programs, from the window model with the
    /// tracker caught up and the titles read now (as for Alt+Tab). Names come from the top bars' cache.
    fn feed_launcher(&mut self) {
        let entries = if self.launcher.feeds() {
            self.switch_entries()
        } else {
            Vec::new()
        };
        let mut env = SysEnv {
            names: self.top.names_mut(),
        };
        self.launcher.feed(&entries, &self.monitors, &mut env);
    }

    /// A window came, went or was renamed, or a name was resolved, while the panel may be open: it is handed the new
    /// list, at most one `launcher::FEED_GAP` later and once for a burst of changes (the feed reads every title).
    /// Nothing happens for a closed panel (its next open takes the list).
    pub(super) fn refresh_launcher_data(&mut self) {
        if self.launcher.is_open() && self.launcher.feeds() {
            self.launcher.feed_later(Instant::now());
            self.arm_launcher_timer();
        }
    }

    /// The window model changed (`dock_message`).
    pub(super) fn on_launcher_apps(&mut self, delta: Delta) {
        if delta.dock || delta.front {
            self.refresh_launcher_data();
        }
    }

    /// The panel's work runs and an open panel is handed the launcher's data (`sync_panel`), then the requests for the
    /// app run.
    fn hand_panel_data(&mut self) {
        self.launcher.sync_panel();
        for request in self.launcher.take_requests() {
            self.launcher_request(request);
        }
    }

    fn launcher_request(&mut self, request: AppRequest) {
        let enabled = self.settings.launcher.enabled;
        match plan_request(&request, self.quitting, enabled, input_since) {
            Reaction::Ignore => {}
            // The footer's "Windows Start": the panel is closed already; Windows' Start opens on the panel's monitor.
            Reaction::WindowsStart => crate::top_bar::open_windows_start(self.panel_monitor()),
            // A restart or shutdown was refused: the panel opens again on its monitor and shows why.
            Reaction::Reopen => {
                let monitor = self.panel_monitor();
                self.show_launcher(monitor, None, false, None);
            }
            Reaction::ReopenRun => {
                if let AppRequest::RunFailed { line, note, tick } = request {
                    // A panel still closing is not opened again here: the launcher keeps the failure and asks again
                    // when that panel's `Closed` runs.
                    if self.launcher.reopen_for_run(line, note, tick) {
                        let monitor = self.panel_monitor();
                        self.show_launcher(monitor, None, false, None);
                        // A panel that was open already took nothing: it must not show the failure at a later open.
                        self.launcher.take_run_failure();
                    }
                }
            }
            Reaction::LogRun => {
                log::info!("launcher: a run failed after the user went on: the panel stays closed");
            }
        }
    }

    /// The monitor the panel is on now: the one it opened on, or the one it followed the cursor to since.
    fn panel_monitor(&mut self) -> Option<Rect> {
        self.launcher_monitor = monitor_after_move(
            &self.monitors,
            self.launcher_monitor,
            crate::launcher::summon::take_moved(),
        );
        self.launcher_monitor
    }

    /// The `launcher.*` settings changed (and at start): the launcher's workers, history and pins follow, the Win key
    /// machine and the Start click are switched, a panel that is open while the launcher is off closes, and one that stays
    /// open is handed the new data.
    pub(super) fn sync_launcher(&mut self) {
        let (enabled, win_key) = {
            let l = &self.settings.launcher;
            (l.enabled, l.win_key)
        };
        self.launcher.apply_settings(&self.settings);
        let open = self.launcher.is_open();
        if !enabled && open {
            // Before the hook's gate goes off: the close gives back the keys the hook still holds for this panel.
            self.launcher.close();
        }
        self.switch.set_launcher(enabled && win_key);
        crate::top_bar::set_launcher_start(enabled);
        if enabled && open {
            // The windows and commands may have been switched: the list follows.
            self.feed_launcher();
            self.hand_panel_data();
        }
        self.arm_launcher_timer();
    }

    /// The first layout reported `DBB_UI_READY`: the launcher's apps thread may start.
    pub(super) fn launcher_ui_ready(&mut self) {
        self.launcher.ui_ready();
    }

    /// The PC resumed from sleep: the pending-updates answer is dropped, and an open panel is handed what that changed.
    pub(super) fn on_launcher_resume(&mut self) {
        self.launcher.on_resume();
        if self.launcher.is_open() {
            self.hand_panel_data();
            self.arm_launcher_timer();
        }
    }

    /// Sets the one timer for the launcher's deadline (the history write), or kills it when nothing waits. Called after
    /// every entry that may move it.
    fn arm_launcher_timer(&self) {
        match self.launcher.deadline() {
            Some(at) => msgs::set_timer(TIMER_LAUNCHER, timer_ms(at, Instant::now())),
            None => msgs::kill_timer(TIMER_LAUNCHER),
        }
    }

    /// The session is ending (`WM_ENDSESSION`): a pick that still waits for the delayed history write goes to the file now.
    pub(super) fn flush_launcher_history(&mut self) {
        self.launcher.flush_history();
    }

    /// `TIMER_LAUNCHER`: the deadline is due: the history write, and the feed of the open panel that a model change asked
    /// for.
    pub(super) fn on_launcher_timer(&mut self) {
        msgs::kill_timer(TIMER_LAUNCHER);
        let now = Instant::now();
        self.launcher.on_deadline(now);
        if self.launcher.take_feed_due(now) && self.launcher.is_open() && self.launcher.feeds() {
            self.feed_launcher();
            self.hand_panel_data();
        }
        self.arm_launcher_timer();
    }

    /// The UI is ending: the panel closes (what it left runs) and the keyboard hook gives the keys back at once (its flags
    /// go off on this call, before its thread is gone), so no key is held for a UI that no longer answers. Called before
    /// the guard is told to restore the taskbar.
    pub(super) fn release_keyboard(&mut self) {
        self.launcher.close();
        self.switch.stop();
        msgs::kill_timer(TIMER_LAUNCHER);
    }
}

#[cfg(test)]
mod tests;

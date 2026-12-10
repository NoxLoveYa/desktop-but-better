//! What a session call's [`Outcome`] does to the panel: the intents and the forced power action go to the launcher
//! (through the link, in order), the timer is merged with the caret's, a close starts the close motion (or closes at
//! once), and the layout follows the view. Also the caret's blink.

use dbb_launcher::intent::Intent;
use dbb_launcher::session::Outcome;

use super::content::Panel;
use super::link::{self, Work};
use super::wake::BLINK_IDLE_MS;
use crate::popup::Reply;

/// Whether a pick hands the foreground to what it starts: an app, a file, a Settings page, Explorer, the account page,
/// Windows' own Start, a command line, a web address or the elevated end of programs (its Windows prompt). A copy, a
/// power action or a close does not: the foreground goes back to the user's window.
pub(super) fn launches(intents: &[Intent]) -> bool {
    intents.iter().any(|i| {
        matches!(
            i,
            Intent::Open { .. }
                | Intent::Locate { .. }
                | Intent::RunAsAdmin { .. }
                | Intent::AccountSettings
                | Intent::WindowsStart
                | Intent::Run { .. }
                | Intent::OpenUrl { .. }
                | Intent::EndElevated { .. }
        )
    })
}

/// Takes the windows to switch to out of `intents` (in order): the panel brings them to the front itself, in its own
/// handler and before it closes (§2.4), so a switch never reaches the launcher.
pub(super) fn take_switches(intents: &mut Vec<Intent>) -> Vec<i64> {
    let mut windows = Vec::new();
    intents.retain(|i| match i {
        Intent::Switch { hwnd } => {
            windows.push(*hwnd);
            false
        }
        _ => true,
    });
    windows
}

/// Two outcomes as one, in order (the data of one `apply_data` is several session calls).
pub(super) fn merge(mut a: Outcome, b: Outcome) -> Outcome {
    a.redraw |= b.redraw;
    a.close |= b.close;
    a.intents.extend(b.intents);
    if b.timer_ms != dbb_launcher::session::Timer::Keep {
        a.timer_ms = b.timer_ms;
    }
    a.forced_power = a.forced_power.or(b.forced_power);
    a
}

impl Panel {
    /// Carries out `o` and answers the host.
    pub(super) fn settle(&mut self, mut o: Outcome) -> Reply {
        let now = self.now();
        if let Some(power) = o.forced_power {
            link::push(Work::Forced(power));
        }
        // The panel holds the foreground, which entitles the plain call: it runs here, before the close below.
        for hwnd in take_switches(&mut o.intents) {
            self.gives_fg |= (self.ports.switch_to)(hwnd);
        }
        if !o.intents.is_empty() {
            if launches(&o.intents) {
                // On the UI thread, before the panel gives the foreground up (§8.3); the launch itself follows on
                // the app's turn, from the launcher.
                (self.ports.allow_foreground)();
                self.gives_fg = true;
            }
            link::push(Work::Intents(o.intents));
        }
        self.wake.session(o.timer_ms, self.last_clock);
        let mut redraw = o.redraw || std::mem::take(&mut self.caret_dirty);
        if redraw {
            self.refresh();
        }
        let mut close = false;
        if o.close {
            close = self.begin_close();
            redraw = true;
        }
        Reply {
            redraw,
            close,
            timer: self.wake.request(now),
        }
    }

    /// The panel is to close. `true`: now (there is no motion to play); `false`: the close motion runs and the frame
    /// that ends it closes the panel.
    pub(super) fn begin_close(&mut self) -> bool {
        self.drag.cancel();
        self.pressed = None;
        !self.motion.close()
    }

    /// Input at `now`: the caret shows and blinks for another ten seconds.
    pub(super) fn touch(&mut self, now: u64) {
        self.last_input = now;
        if !self.caret_on {
            self.caret_on = true;
            self.caret_dirty = true;
        }
        if !self.wake.blinking() {
            self.wake.blink(self.blink_ms.map(|ms| now + u64::from(ms)));
        }
    }

    /// The blink timer fired: the caret flips, or, after ten seconds without input, stays on and the timer stops.
    pub(super) fn blink_step(&mut self, now: u64) {
        let idle = now.saturating_sub(self.last_input) >= BLINK_IDLE_MS;
        let Some(ms) = self.blink_ms.filter(|_| !idle) else {
            self.caret_dirty |= !self.caret_on;
            self.caret_on = true;
            self.wake.blink(None);
            return;
        };
        self.caret_on = !self.caret_on;
        self.caret_dirty = true;
        self.wake.blink(Some(now + u64::from(ms)));
    }
}

#[cfg(test)]
mod tests;

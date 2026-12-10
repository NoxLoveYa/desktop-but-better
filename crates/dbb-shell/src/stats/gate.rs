//! When the stats worker samples (`docs/status-items-extra.md` 6.2): one pure function from what the app knows to how often
//! the worker reads and which values.

use std::time::Duration;

use dbb_win::stats::{Rate, Wanted};

/// How often the open popover reads.
pub const POPOVER_INTERVAL: Duration = Duration::from_secs(1);
/// The bar's interval is kept between these (`top_bar.stats_interval` is 1 to 5 whole seconds).
const MIN_INTERVAL: Duration = Duration::from_secs(1);
const MAX_INTERVAL: Duration = Duration::from_secs(5);

/// Everything the sampling rate depends on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Gate {
    /// `top_bar.stats`.
    pub setting: bool,
    /// At least one of the five `top_bar.stats_*` values is on.
    pub any_value_on: bool,
    /// Some top bar placed the item and its monitor runs no fullscreen app ([`visible_bar`]).
    pub shown_on_a_visible_bar: bool,
    /// The stats popover is open, or pinned and not hidden by a fullscreen app.
    pub popover_shown: bool,
    /// Some display is on (`GUID_CONSOLE_DISPLAY_STATE`: off only while every display sleeps).
    pub display_on: bool,
    /// The session is not locked or disconnected.
    pub unlocked: bool,
    /// The PC is not suspended.
    pub awake: bool,
    /// `top_bar.stats_interval`.
    pub interval: Duration,
}

/// How often the worker reads: nothing while the setting is off, the PC sleeps, the session is locked or the screens are
/// off; nothing while nobody can see the values (the popover is closed and no bar that shows the item is visible); every
/// second while the popover is shown; the bar's interval otherwise.
pub fn rate(g: &Gate) -> Rate {
    if !g.setting || !g.awake || !g.unlocked || !g.display_on {
        return Rate::Off;
    }
    if g.popover_shown {
        return Rate::Every(POPOVER_INTERVAL);
    }
    if g.any_value_on && g.shown_on_a_visible_bar {
        return Rate::Every(g.interval.clamp(MIN_INTERVAL, MAX_INTERVAL));
    }
    Rate::Off
}

/// The values to read: the bar's own, or all of them while the popover is shown (it draws every section).
pub fn wanted(popover_shown: bool, bar: Wanted) -> Wanted {
    if popover_shown {
        Wanted::ALL
    } else {
        bar
    }
}

/// Some bar that shows the item (`placed`: the monitors whose bar placed it) is not behind a fullscreen app
/// (`fullscreen`: the monitors with one). A game on one monitor does not stop the reading while the other monitor's bar shows
/// the item (owner decision D9).
pub fn visible_bar(placed: &[String], fullscreen: &[String]) -> bool {
    placed.iter().any(|d| !fullscreen.contains(d))
}

/// Whether the session counts as unlocked after the `WM_WTSSESSION_CHANGE` `change`: lock (7) and the console or remote
/// disconnects (2, 4) close it; unlock (8), the console or remote connects (1, 3) and a logon (5) open it; the rest leave it.
pub fn session_unlocked(change: usize, current: bool) -> bool {
    match change {
        2 | 4 | 7 => false,
        1 | 3 | 5 | 8 => true,
        _ => current,
    }
}

#[cfg(test)]
mod tests;

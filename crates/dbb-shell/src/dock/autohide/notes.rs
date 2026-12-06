//! What an auto-hiding dock says in the log (info, rate limited): one line per phase change (hidden, revealing, shown,
//! hiding) with the reason, and one line when a request to reveal it did not bring it up. So a dock that is stuck hidden
//! shows in the log what it was told and what it believed.

use std::cell::RefCell;
use std::time::{Duration, Instant};

use super::{Machine, Phase};

/// The notes allowed in one [`WINDOW`]: a flapping cover (a window dragged back and forth) would otherwise log a line per
/// step. Four lines make one full round of the dock.
const MAX_LINES: u32 = 24;
/// The span the budget of [`MAX_LINES`] is for.
const WINDOW: Duration = Duration::from_secs(60);

/// The rate limit of the notes: [`MAX_LINES`] per [`WINDOW`], the lines held back are counted into the next one logged.
#[derive(Clone, Copy, Debug, Default)]
pub struct Limit {
    window_start: Option<Instant>,
    used: u32,
    held_back: u32,
}

impl Limit {
    /// A note at `now`: `Some(n)` when it is logged (`n` notes were held back since the last one), `None` when it is held
    /// back (the budget of this window is used up).
    pub fn admit(&mut self, now: Instant) -> Option<u32> {
        let fresh = self
            .window_start
            .is_none_or(|t| now.saturating_duration_since(t) >= WINDOW);
        if fresh {
            self.window_start = Some(now);
            self.used = 0;
        }
        if self.used >= MAX_LINES {
            self.held_back += 1;
            return None;
        }
        self.used += 1;
        Some(std::mem::take(&mut self.held_back))
    }
}

thread_local! {
    /// One budget for every dock (the UI thread logs them all).
    static LIMIT: RefCell<Limit> = RefCell::new(Limit::default());
}

/// Logs `line()` at info when the budget allows (the line is not built otherwise).
fn note(line: impl FnOnce() -> String) {
    if !log::log_enabled!(log::Level::Info) {
        return;
    }
    let Some(held_back) = LIMIT.with(|l| l.borrow_mut().admit(Instant::now())) else {
        return;
    };
    if held_back == 0 {
        log::info!("{}", line());
    } else {
        log::info!("{} ({held_back} notes held back before this one)", line());
    }
}

impl Machine {
    /// Why the dock comes up now, from what asks for it (the same inputs [`Machine::step`] reads, strongest first).
    pub fn reveal_reason(&self) -> &'static str {
        if self.start {
            "Start is open on its monitor"
        } else if self.over {
            "the cursor is on the trigger or the dock"
        } else if self.held {
            "a hold (a drag, a menu or a hover preview)"
        } else if !self.cover {
            "nothing covers it (the cover ended)"
        } else {
            "no reason in the inputs"
        }
    }

    /// Why the dock goes down now.
    pub fn hide_reason(&self) -> &'static str {
        if self.cover && !self.over && !self.held && !self.start {
            "the front window covers it and nothing holds it (the leave time ran out)"
        } else {
            "no reason in the inputs"
        }
    }

    /// Every input of the rule, for a note about a request that did not bring the dock up.
    pub fn describe(&self) -> String {
        format!(
            "phase {:?}, cursor {}, held {}, Start {}, cover {}, cover ending {}, leave timer {}",
            self.phase, self.over, self.held, self.start, self.cover, self.uncovering, self.armed
        )
    }
}

/// The dock on `device` starts to move: up (`reveal`) or down, for the reason `m` gives.
pub fn moving(device: &str, reveal: bool, m: &Machine) {
    note(|| {
        if reveal {
            format!("dock autohide {device}: revealing: {}", m.reveal_reason())
        } else {
            format!("dock autohide {device}: hiding: {}", m.hide_reason())
        }
    });
}

/// The slide of the dock on `device` ended: it was `phase` (revealing or hiding) and is now shown or hidden.
pub fn arrived(device: &str, phase: Phase) {
    let now = match phase {
        Phase::Revealing => "shown",
        Phase::Hiding => "hidden",
        Phase::Hidden | Phase::Shown => return,
    };
    note(|| format!("dock autohide {device}: {now}"));
}

/// A request to reveal the dock on `device` (`request`: what asked) left it hidden, with the inputs it had; `fullscreen`:
/// the dock's monitor has a fullscreen app (its trigger is off then).
pub fn refused(device: &str, request: &str, m: &Machine, fullscreen: bool) {
    note(|| {
        format!(
            "dock autohide {device}: reveal refused ({request} but the dock is hidden; fullscreen app {fullscreen}; {})",
            m.describe()
        )
    });
}

/// A trigger window posted for a reveal that no dock owns (a stale window, or a dock whose bar is gone).
pub fn stray_trigger(window: usize) {
    note(|| {
        format!("dock autohide: reveal refused (trigger window {window:#x} belongs to no dock)")
    });
}

/// The trigger of the hidden dock on `device` is not what the cursor finds at its place: `under` (a window of `class`) is
/// above it. The trigger is raised again.
pub fn covered_trigger(device: &str, under: isize, class: &str) {
    note(|| {
        format!(
            "dock autohide {device}: the trigger is covered by window {under:#x} ({class}); raised again"
        )
    });
}

/// The window the cursor finds at the place of a dock's trigger (`under`, 0: none) is not the trigger (`own`): something
/// topmost lies over it and the cursor never reaches it.
pub fn trigger_covered(under: isize, own: isize) -> bool {
    under != 0 && under != own
}

#[cfg(test)]
mod tests;

//! The one log line of an Alt+Tab session: what a failed quick tap leaves in `dbb-shell.log` (`docs/window-switching.md`
//! 3.5). Pure: the overlay fills a [`Trace`] while the session runs and logs [`Trace::line`] when it closes.

use super::overlay::Activation;
use crate::apps::{focus::Way, Hwnd};
use crate::popup::CloseReason;

/// How the session ended, as far as the overlay knows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    /// Switched to `hwnd`, entry `index` of the list; `way` is what the activation returned (`None`: nothing to do).
    Switched {
        hwnd: Hwnd,
        index: usize,
        how: Activation,
        way: Option<Way>,
    },
    /// Esc, or the list emptied.
    Cancelled,
}

/// What one session did.
#[derive(Clone, Debug, Default)]
pub struct Trace {
    pub id: u32,
    /// The tick of the first Tab (the hook's), and how old that was when the UI took it.
    pub open_tick: u32,
    pub age_ms: u32,
    /// Windows in the list at the start, and the window in front then (`0`: none).
    pub windows: usize,
    pub front: Hwnd,
    /// The glass was drawn before the session ended.
    pub shown: bool,
    /// The tick of the hook's `Commit` (Alt's release), when one arrived.
    pub commit_tick: Option<u32>,
    pub end: Option<End>,
    /// What each step of the activation did (`dbb_activate::Report::describe`); empty when nothing was raised. A switch whose
    /// plain call was refused (`Queued`) ends on a thread of its own, which logs the rest in its own line.
    pub raise: String,
    /// The hook sent its menu mask key while a fullscreen app was in front (`switcher.in_fullscreen`).
    pub hook_mask_over_fullscreen: bool,
}

impl Trace {
    /// Milliseconds from the first Tab to Alt's release, both ticks of the hook's events.
    pub fn tap_ms(&self) -> Option<u32> {
        self.commit_tick
            .map(|t| t.wrapping_sub(self.open_tick))
            .filter(|ms| *ms < 60_000)
    }

    /// The session's log line. `reason`: why the popup closed.
    pub fn line(&self, reason: CloseReason) -> String {
        let end = match self.end {
            Some(End::Switched {
                hwnd,
                index,
                how,
                way,
            }) => {
                let way = way.map_or("-".to_string(), |w| format!("{w:?}"));
                let steps = if self.raise.is_empty() {
                    String::new()
                } else {
                    format!(" [{}]", self.raise)
                };
                format!(
                    "switched to {hwnd:#x} (entry {}/{}), {how:?}, activation {way}{steps}",
                    index + 1,
                    self.windows
                )
            }
            Some(End::Cancelled) => "cancelled".to_string(),
            None => "closed without a switch".to_string(),
        };
        let tap = self
            .tap_ms()
            .map_or("no Alt release from the hook".to_string(), |ms| {
                format!("Alt released {ms} ms after Tab")
            });
        let masks = if self.hook_mask_over_fullscreen {
            ", the hook sent its mask key over a fullscreen app (its anti-cheat sees the key)"
        } else {
            ""
        };
        format!(
            "switcher: session {} {end}; front {:#x}, {} windows, glass {}, {tap}, UI took Open after {} ms{masks}, closed ({reason:?})",
            self.id,
            self.front,
            self.windows,
            if self.shown { "shown" } else { "never shown" },
            self.age_ms,
        )
    }
}

#[cfg(test)]
mod tests;

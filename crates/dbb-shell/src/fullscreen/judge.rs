//! The window choice of the fullscreen rule (docs/shell-design.md 4.4): [`judge_by`] says which window, if any, makes a
//! monitor a fullscreen one, and [`Source`] how it was found.

use dbb_win::backdrop::fullscreen;

use super::{Candidate, Focus};
use crate::bar::Rect;

/// How many pixels per edge the front window of a monitor may be short of covering it when it is the window last judged
/// fullscreen there ([`judge_by`], `known`). A game that loses the focus can give a pixel back to the auto-hiding taskbar
/// (the owner's log: a 2560x1440 game read `0,0,2560,1439` with our panel in the foreground).
pub const SLACK_PX: i32 = 2;

/// Which window a fullscreen verdict was made on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// The foreground window.
    Foreground,
    /// The front window of the monitor (the foreground is elsewhere).
    Front,
    /// The front window of the monitor, which is the window last judged fullscreen there and is up to [`SLACK_PX`] short
    /// of covering it.
    FrontNear,
}

/// Does the window whose frame is `frame` sit on `monitor`? By its centre, so a fullscreen window whose frame is a pixel
/// larger than its monitor is not taken for a window of the next one.
pub(super) fn is_on(frame: Rect, monitor: Rect) -> bool {
    let (x, y) = (
        (frame.left + frame.right) / 2,
        (frame.top + frame.bottom) / 2,
    );
    (monitor.left..monitor.right).contains(&x) && (monitor.top..monitor.bottom).contains(&y)
}

/// `frame` grown by [`SLACK_PX`] on every side: it covers a monitor exactly when `frame` is at most that short.
fn grown(frame: Rect) -> Rect {
    Rect {
        left: frame.left - SLACK_PX,
        top: frame.top - SLACK_PX,
        right: frame.right + SLACK_PX,
        bottom: frame.bottom + SLACK_PX,
    }
}

/// Is a fullscreen app on `monitor`? The rule is per monitor (docs/shell-design.md 4.4): the **front window of the
/// monitor** decides, as for the auto-hiding dock (`dock::dodge`). That is the foreground window when it is on the monitor,
/// else `front`, the last active app window there. So a game that covers a monitor stays fullscreen while the focus is on
/// another one (a click on a bar of the first monitor, our menu or popover, a window on the other monitor): its bars do
/// not come back over the game. `front` is read only when the focus does not decide.
///
/// `handle` is the monitor's `HMONITOR`, for [`Focus::Shell`]: a shell surface on this monitor says it is not fullscreen
/// (Start over a game brings the bars of that monitor back); on another monitor it says nothing.
///
/// A focused window that covers this monitor decides first, so one that spans two monitors makes both fullscreen; one
/// that does not cover it but is on it (by its centre) says it is not; a window of another monitor leaves it to `front`.
///
/// `known` is the window last judged fullscreen on this monitor (`Candidate::hwnd`): only as the front window, only that
/// one, it may be up to [`SLACK_PX`] short per edge. Any other window, and the foreground one, must cover exactly, so a
/// borderless window that leaves a pixel on purpose is never taken for a game.
pub fn judge_by(
    focus: Focus,
    front: impl FnOnce() -> Option<Candidate>,
    monitor: Rect,
    handle: isize,
    known: Option<isize>,
) -> Option<(Candidate, Source)> {
    let covers = |c: &Candidate, frame: Rect| {
        fullscreen::is_fullscreen_window(frame, monitor, c.style, c.ex_style)
    };
    let front_verdict = || {
        let c = front()?;
        if covers(&c, c.frame) {
            Some((c, Source::Front))
        } else if known == Some(c.hwnd) && covers(&c, grown(c.frame)) {
            Some((c, Source::FrontNear))
        } else {
            None
        }
    };
    match focus {
        Focus::App(c) if covers(&c, c.frame) => Some((c, Source::Foreground)),
        Focus::App(c) if is_on(c.frame, monitor) => None,
        Focus::Shell(h) if h == handle => None,
        _ => front_verdict(),
    }
}

/// [`judge_by`] as a bool, with no remembered window.
#[cfg(test)]
pub fn judge(
    focus: Focus,
    front: impl FnOnce() -> Option<Candidate>,
    monitor: Rect,
    handle: isize,
) -> bool {
    judge_by(focus, front, monitor, handle, None).is_some()
}

/// The window of a fullscreen verdict for the log line (`" (by ...)"`; nothing when there is none).
pub fn describe_verdict(by: Option<(Candidate, Source)>) -> String {
    by.map_or_else(String::new, |(c, source)| {
        format!(
            " (by the {} window: frame {},{},{},{}, style {:#x}, ex style {:#x})",
            match source {
                Source::Foreground => "foreground",
                Source::Front => "front",
                Source::FrontNear => "front (slack used)",
            },
            c.frame.left,
            c.frame.top,
            c.frame.right,
            c.frame.bottom,
            c.style,
            c.ex_style
        )
    })
}

#[cfg(test)]
mod tests;

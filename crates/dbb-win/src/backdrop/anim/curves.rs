//! DWM's window animations as data: the types that describe a curve and the lookup of the measured
//! curves ([`curves_for`]).
//!
//! A curve is `from` until `delay_ms`, then `from -> to` over `duration_ms` along one cubic Bezier
//! easing, then `to`. Times are milliseconds after the Win32 call that starts the change
//! (`ShowWindow`, `DestroyWindow`); the animator starts from the WinEvent that announces the call,
//! [`EventCurves::call_to_hook_ms`] later. The numbers themselves are in `measured.rs`.

use super::measured::{CLOSE, HIDE, MAXIMIZE, MINIMIZE, OPEN, RESHOW, RESTORE, RESTORE_DOWN};
/// The window changes DWM animates (or, for `Reshow`, does not).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Event {
    /// The first `ShowWindow` of a new window.
    Open,
    /// `ShowWindow(SW_HIDE)`.
    Hide,
    /// `ShowWindow` of a window that was hidden.
    Reshow,
    /// `ShowWindow(SW_SHOWMINNOACTIVE)`.
    Minimize,
    /// `ShowWindow(SW_SHOWNOACTIVATE)` of a minimised window.
    Restore,
    /// `ShowWindow(SW_MAXIMIZE)`.
    Maximize,
    /// `ShowWindow(SW_RESTORE)` of a maximised window.
    RestoreDown,
    /// `DestroyWindow` of a visible window.
    Close,
}

impl Event {
    /// The order of the measurement chain of one window.
    pub const ALL: [Event; 8] = [
        Event::Open,
        Event::Hide,
        Event::Reshow,
        Event::Minimize,
        Event::Restore,
        Event::Maximize,
        Event::RestoreDown,
        Event::Close,
    ];

    /// The word used in logs and on the command line.
    /// The word used in logs and on the command line.
    pub fn name(self) -> &'static str {
        match self {
            Event::Open => "open",
            Event::Hide => "hide",
            Event::Reshow => "reshow",
            Event::Minimize => "minimize",
            Event::Restore => "restore",
            Event::Maximize => "maximize",
            Event::RestoreDown => "restore-down",
            Event::Close => "close",
        }
    }

    /// The event with this [`name`](Self::name).
    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|e| e.name() == s)
    }
}

/// One animated value.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Curve {
    /// Value before the delay.
    pub from: f32,
    /// Value after the end.
    pub to: f32,
    /// Time before the change starts.
    pub delay_ms: f32,
    /// Time the change takes.
    pub duration_ms: f32,
    /// `cubic-bezier(x1, y1, x2, y2)`, control points in the unit square.
    pub bezier: [f32; 4],
}

/// `y` of the cubic Bezier with end points (0, 0) and (1, 1) and control points `c` at the
/// abscissa `u` (0..=1), by bisection on the parameter (`x1` and `x2` in 0..=1 make `x`
/// monotone).
pub fn cubic_bezier(c: [f32; 4], u: f32) -> f32 {
    let axis = |p1: f32, p2: f32, t: f32| {
        let s = 1.0 - t;
        3.0 * s * s * t * p1 + 3.0 * s * t * t * p2 + t * t * t
    };
    // The ends exactly (bisection stops a rounding short of them).
    if u <= 0.0 {
        return 0.0;
    }
    if u >= 1.0 {
        return 1.0;
    }
    let (mut lo, mut hi) = (0.0f32, 1.0f32);
    for _ in 0..40 {
        let mid = (lo + hi) / 2.0;
        if axis(c[0], c[2], mid) < u {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    axis(c[1], c[3], (lo + hi) / 2.0)
}

impl Curve {
    /// The value at `t_ms` after the call.
    pub fn value_at(&self, t_ms: f32) -> f32 {
        let u = (t_ms - self.delay_ms) / self.duration_ms.max(1e-3);
        self.from + (self.to - self.from) * cubic_bezier(self.bezier, u)
    }

    /// The time at which the animation is over.
    pub fn end_ms(&self) -> f32 {
        self.delay_ms + self.duration_ms
    }
}

/// What a window's scale animation is about.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Anchor {
    /// No scale animation.
    None,
    /// The point `centre of GetWindowRect + (dx, dy)`, in pixels at 96 DPI (not measured at other DPI).
    WindowCentre {
        /// Offset right of the centre.
        dx: f32,
        /// Offset below the centre.
        dy: f32,
    },
    /// The taskbar button of the window (minimise and restore): the point the window shrinks to or
    /// grows from, `(1390.2, 1391.5)` on the test machine, found per run from the animation itself.
    TaskbarButton,
}

/// DWM's animation of one event for a window with a system frame (`WS_OVERLAPPEDWINDOW`, an owned
/// dialog), as fitted from the runs named in the comments. Times are ms after the Win32 call.
#[derive(Clone, Copy, Debug)]
pub struct EventCurves {
    /// The event these curves are for.
    pub event: Event,
    /// Opacity of the window, `None` when it does not fade (it appears or vanishes in one frame).
    pub opacity: Option<Curve>,
    /// Scale of the whole window about `anchor`, `None` when it does not scale.
    pub scale: Option<Curve>,
    /// What the scale is about.
    pub anchor: Anchor,
    /// Maximise and restore-down: progress (0 to 1) of all four edges from the old rectangle to the new
    /// one (the top edge of the client area differs, see the README).
    pub morph: Option<Curve>,
    /// Median delay from the Win32 call to the WinEvent that announces it reaching a hook thread: the
    /// animator's clock starts there, so the call was this long before.
    pub call_to_hook_ms: f32,
    /// A window that vanishes at once at the end of its animation (minimise): when.
    pub vanishes_ms: Option<f32>,
    /// How long after the call the window's DWM thumbnail went blank; `None` when it stays drawn for as
    /// long as the window exists (hidden or minimised).
    pub thumbnail_blank_ms: Option<f32>,
    /// A window that shows at full opacity in one frame some time after the call (restore: the first
    /// visible frame is 12.6 ms after it, sd 2.0), when the thumbnail may start to show: before that it is
    /// drawn at opacity 0 (a small window at the taskbar button where the screen has nothing yet). Set
    /// 5 ms ahead of the screen: the first update after the event is made at once and the next only a
    /// tick later (16.7 ms at the 60 fps cap), so a thumbnail that waits for 12.6 ms shows up to a tick late.
    pub appears_ms: Option<f32>,
    /// Maximise and restore-down: the progress of the morph as a table `(ms after the call, progress)`,
    /// linear between its points, when one Bezier does not follow it (it has a start as slow as a
    /// tenth of the travel in 100 ms, and then a knee that moves 200 px in one frame). Used instead of
    /// `morph` when there is one.
    pub morph_table: Option<&'static [(f32, f32)]>,
}

/// The progress of a table at `ms`: its first value before the first point, its last after the last,
/// linear in between.
pub fn table_value(table: &[(f32, f32)], ms: f32) -> f32 {
    let (Some(first), Some(last)) = (table.first(), table.last()) else {
        return 0.0;
    };
    if ms <= first.0 {
        return first.1;
    }
    if ms >= last.0 {
        return last.1;
    }
    let i = table.partition_point(|p| p.0 <= ms);
    let (a, b) = (table[i - 1], table[i]);
    a.1 + (b.1 - a.1) * (ms - a.0) / (b.0 - a.0)
}

impl EventCurves {
    /// The progress of the maximise or restore-down morph (0 to 1) at `ms` after the call, `None` for
    /// an event that has none.
    pub fn morph_progress(&self, ms: f32) -> Option<f32> {
        match (self.morph_table, self.morph) {
            (Some(table), _) => Some(table_value(table, ms)),
            (None, Some(c)) => Some(c.value_at(ms)),
            (None, None) => None,
        }
    }

    /// When the morph is over.
    pub fn morph_end_ms(&self) -> Option<f32> {
        match (self.morph_table, self.morph) {
            (Some(table), _) => table.last().map(|p| p.0),
            (None, Some(c)) => Some(c.end_ms()),
            (None, None) => None,
        }
    }
}

/// The curves of an event.
pub fn curves_for(event: Event) -> &'static EventCurves {
    match event {
        Event::Open => &OPEN,
        Event::Hide => &HIDE,
        Event::Reshow => &RESHOW,
        Event::Minimize => &MINIMIZE,
        Event::Restore => &RESTORE,
        Event::Maximize => &MAXIMIZE,
        Event::RestoreDown => &RESTORE_DOWN,
        Event::Close => &CLOSE,
    }
}

#[cfg(test)]
mod tests;

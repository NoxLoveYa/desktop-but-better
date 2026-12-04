//! LB2b-2: DWM's window animations as data, for the animator of LB2b-3 and LB2b-4.
//!
//! Every value below was fitted by `--test anim-measure` (`selftest/anim_measure.rs`,
//! `anim_report.rs`) from a monitor capture at the compositor rate; the source CSV of each curve is
//! named in the comment above it, the numbers of runs and the spread in `README.md`. A curve is
//! `from` until `delay_ms`, then `from -> to` over `duration_ms` along one cubic Bezier easing,
//! then `to`. Times are milliseconds after the Win32 call that starts the change (`ShowWindow`,
//! `DestroyWindow`), which is what the harness measures with the clock of the capture frames; the
//! animator starts from the WinEvent that announces the call, `HOOK_DELAY_MS` later (see there).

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

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|e| e.name() == s)
    }
}

/// One animated value.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Curve {
    pub from: f32,
    pub to: f32,
    pub delay_ms: f32,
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
    WindowCentre { dx: f32, dy: f32 },
    /// The taskbar button of the window (minimise and restore): the point the window shrinks to or
    /// grows from, `(1390.2, 1391.5)` on the test machine, found per run from the animation itself.
    TaskbarButton,
}

/// DWM's animation of one event for a window with a system frame (`WS_OVERLAPPEDWINDOW`, an owned
/// dialog), as fitted from the runs named in the comments. Times are ms after the Win32 call.
#[derive(Clone, Copy, Debug)]
pub struct EventCurves {
    pub event: Event,
    /// Opacity of the window, `None` when it does not fade (it appears or vanishes in one frame).
    pub opacity: Option<Curve>,
    /// Scale of the whole window about `anchor`, `None` when it does not scale.
    pub scale: Option<Curve>,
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
}

const fn curve(from: f32, to: f32, delay_ms: f32, duration_ms: f32, bezier: [f32; 4]) -> Curve {
    Curve {
        from,
        to,
        delay_ms,
        duration_ms,
        bezier,
    }
}

// Source: `out/anim-<event>-framed.csv` (10 runs of the chain on a `WS_OVERLAPPEDWINDOW` client area of
// 480x320 at (640, 300), Windows 11 build 26300, 280 Hz, 96 DPI, `SPI_GETANIMATION.iMinAnimate = 1`,
// `SPI_GETCLIENTAREAANIMATION = 1`), fitted by `--test anim-measure` (`out/anim-curves-framed.txt`).
// Runs are lined up on their own half-way time before fitting; the start of the animation varies by one
// to two compositor frames from run to run (README, "LB2b-2 results").

/// open: 10 runs. opacity rms 0.011, scale rms 0.0004 (0.2 px). The window first shows 13 ms after the
/// call at about 7 % opacity and scale 0.84.
pub const OPEN: EventCurves = EventCurves {
    event: Event::Open,
    opacity: Some(curve(0.0, 1.0, 8.6, 75.8, [0.01, 0.11, 0.26, 0.33])),
    scale: Some(curve(0.815, 1.0, 0.0, 234.0, [0.11, 0.72, 0.52, 0.97])),
    anchor: Anchor::WindowCentre {
        dx: -63.8,
        dy: -32.0,
    },
    morph: None,
    call_to_hook_ms: 1.3,
    vanishes_ms: None,
    thumbnail_blank_ms: None,
};

/// hide: 10 runs. opacity rms 0.003, scale rms 0.0006 (0.3 px). The thumbnail stays drawn (at least
/// 2.5 s).
pub const HIDE: EventCurves = EventCurves {
    event: Event::Hide,
    opacity: Some(curve(1.0, 0.0, 5.4, 143.0, [0.00, 0.05, 1.00, 0.93])),
    scale: Some(curve(1.0, 0.95, 8.0, 84.3, [0.00, 0.12, 1.00, 0.35])),
    anchor: Anchor::WindowCentre {
        dx: -62.7,
        dy: -30.6,
    },
    morph: None,
    call_to_hook_ms: 0.6,
    vanishes_ms: None,
    thumbnail_blank_ms: None,
};

/// reshow: 10 runs. No animation: the window shows in one frame 10 to 14 ms after the call.
pub const RESHOW: EventCurves = EventCurves {
    event: Event::Reshow,
    opacity: None,
    scale: None,
    anchor: Anchor::None,
    morph: None,
    call_to_hook_ms: 1.4,
    vanishes_ms: None,
    thumbnail_blank_ms: None,
};

/// minimize: 10 runs. scale rms 0.0046 (2.2 px). The scale was followed down to 0.14; the end value is
/// extrapolated. The thumbnail stays drawn (at least 1.5 s).
pub const MINIMIZE: EventCurves = EventCurves {
    event: Event::Minimize,
    opacity: None,
    scale: Some(curve(1.0, 0.056, 6.8, 167.4, [0.80, 0.00, 0.96, 0.68])),
    anchor: Anchor::TaskbarButton,
    morph: None,
    call_to_hook_ms: 2.1,
    vanishes_ms: Some(172.2),
    thumbnail_blank_ms: None,
};

/// restore (from minimised): 10 runs. scale rms 0.0026 (1.2 px). The window is at full opacity from its
/// first frame, about 10 ms after the call.
pub const RESTORE: EventCurves = EventCurves {
    event: Event::Restore,
    opacity: None,
    scale: Some(curve(0.156, 1.0, 9.8, 172.7, [0.02, 0.00, 0.08, 1.00])),
    anchor: Anchor::TaskbarButton,
    morph: None,
    call_to_hook_ms: 1.7,
    vanishes_ms: None,
    thumbnail_blank_ms: None,
};

/// maximize: 10 runs, the `right` edge of the client area (left and bottom follow the same curve within
/// 1 px of fit; the top edge does not): rms 6.4 px over 1440 px of travel. Not a single smooth Bezier
/// (a slow start, then 200 px in one frame, then a slow end): the largest one-frame step is 207 px at
/// 130 ms.
pub const MAXIMIZE: EventCurves = EventCurves {
    event: Event::Maximize,
    opacity: None,
    scale: None,
    anchor: Anchor::None,
    morph: Some(curve(0.0, 1.0, 13.7, 276.5, [0.80, 0.04, 0.00, 0.96])),
    call_to_hook_ms: 5.5,
    vanishes_ms: None,
    thumbnail_blank_ms: None,
};

/// restore-down (from maximised): 10 runs, `right` edge, rms 6.1 px over 1440 px. Same curve as maximize
/// run backwards (progress from the maximised rectangle to the normal one).
pub const RESTORE_DOWN: EventCurves = EventCurves {
    event: Event::RestoreDown,
    opacity: None,
    scale: None,
    anchor: Anchor::None,
    morph: Some(curve(0.0, 1.0, 15.5, 277.6, [0.80, 0.03, 0.00, 0.97])),
    call_to_hook_ms: 2.8,
    vanishes_ms: None,
    thumbnail_blank_ms: None,
};

/// close: 10 runs. opacity rms 0.006, scale rms 0.0007 (0.3 px). The window's thumbnail went blank
/// 173.9 ms after the call (164 to 180 ms over the runs), about 30 ms after the fade ends.
pub const CLOSE: EventCurves = EventCurves {
    event: Event::Close,
    opacity: Some(curve(1.0, 0.0, 6.5, 142.0, [0.00, 0.07, 1.00, 0.94])),
    scale: Some(curve(1.0, 0.95, 5.2, 85.7, [0.79, 0.46, 1.00, 0.58])),
    anchor: Anchor::WindowCentre {
        dx: -62.7,
        dy: -30.6,
    },
    morph: None,
    call_to_hook_ms: 1.5,
    vanishes_ms: None,
    thumbnail_blank_ms: Some(173.9),
};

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

/// Whether DWM animates a window of this kind at all (the matrix of the README): only windows with a
/// system frame do. `WS_POPUP` windows (also with a class drop shadow), tool windows
/// (`WS_EX_TOOLWINDOW`), layered windows and windows with `DWMWA_TRANSITIONS_FORCEDISABLED` appear,
/// vanish, minimise and maximise in one frame.
pub fn kind_is_animated(kind: &str) -> bool {
    matches!(kind, "framed" | "dialog")
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn event_names_round_trip() {
        for e in Event::ALL {
            assert_eq!(Event::parse(e.name()), Some(e));
        }
        assert_eq!(Event::parse("snap"), None);
    }

    #[test]
    fn the_bezier_is_monotone_and_hits_its_ends() {
        for c in [
            [0.0, 0.0, 0.0, 1.0],
            [1.0, 0.0, 1.0, 1.0],
            [0.42, 0.0, 0.58, 1.0],
            [0.33, 0.33, 0.67, 0.67],
        ] {
            assert!(cubic_bezier(c, 0.0).abs() < 1e-4);
            assert!((cubic_bezier(c, 1.0) - 1.0).abs() < 1e-4);
            let mut last = 0.0;
            for i in 0..=200 {
                let v = cubic_bezier(c, i as f32 / 200.0);
                assert!(v >= last - 1e-5, "{c:?} at {i}");
                last = v;
            }
        }
    }

    #[test]
    fn a_curve_holds_from_before_the_delay_and_to_after_the_end() {
        let c = Curve {
            from: 0.9,
            to: 1.0,
            delay_ms: 5.0,
            duration_ms: 200.0,
            bezier: [0.0, 0.0, 0.0, 1.0],
        };
        assert_eq!(c.value_at(-100.0), 0.9);
        assert_eq!(c.value_at(5.0), 0.9);
        assert!((c.value_at(c.end_ms()) - 1.0).abs() < 1e-4);
        assert_eq!(c.value_at(10_000.0), 1.0);
    }

    #[test]
    fn every_stored_curve_is_monotone_and_hits_its_end_values() {
        for e in Event::ALL {
            let ec = curves_for(e);
            assert_eq!(ec.event, e);
            assert!(
                ec.call_to_hook_ms > 0.0 && ec.call_to_hook_ms < 10.0,
                "{e:?}"
            );
            for c in [ec.opacity, ec.scale, ec.morph].into_iter().flatten() {
                assert!(
                    c.bezier.iter().all(|v| (0.0..=1.0).contains(v)),
                    "{e:?}: control points outside the unit square: {c:?}"
                );
                assert!(c.delay_ms >= 0.0 && c.duration_ms > 0.0, "{e:?}: {c:?}");
                // `from` until the delay, `to` from the end on.
                assert!((c.value_at(-20.0) - c.from).abs() < 1e-6, "{e:?}: {c:?}");
                assert!(
                    (c.value_at(c.delay_ms) - c.from).abs() < 1e-4,
                    "{e:?}: {c:?}"
                );
                assert!((c.value_at(c.end_ms()) - c.to).abs() < 1e-3, "{e:?}: {c:?}");
                assert!(
                    (c.value_at(c.end_ms() + 1000.0) - c.to).abs() < 1e-6,
                    "{e:?}: {c:?}"
                );
                // Monotone, and never outside `from` and `to`.
                let direction = (c.to - c.from).signum();
                let (lo, hi) = (c.from.min(c.to) - 1e-4, c.from.max(c.to) + 1e-4);
                let mut last = c.from;
                for i in 0..=500 {
                    let v = c.value_at(c.end_ms() * i as f32 / 500.0);
                    assert!(
                        (v - last) * direction >= -1e-5,
                        "{e:?}: {c:?} is not monotone at step {i}"
                    );
                    assert!(
                        (lo..=hi).contains(&v),
                        "{e:?}: {c:?} leaves its range at step {i}: {v}"
                    );
                    last = v;
                }
            }
        }
    }

    #[test]
    fn the_stored_events_match_what_was_measured_of_them() {
        // Which signal each event has (the matrix of the README).
        for e in [Event::Open, Event::Hide, Event::Close] {
            let ec = curves_for(e);
            assert!(
                ec.opacity.is_some() && ec.scale.is_some() && ec.morph.is_none(),
                "{e:?}"
            );
            assert!(matches!(ec.anchor, Anchor::WindowCentre { .. }), "{e:?}");
        }
        for e in [Event::Minimize, Event::Restore] {
            let ec = curves_for(e);
            assert!(
                ec.opacity.is_none() && ec.scale.is_some() && ec.anchor == Anchor::TaskbarButton,
                "{e:?}"
            );
        }
        for e in [Event::Maximize, Event::RestoreDown] {
            let ec = curves_for(e);
            assert!(
                ec.morph.is_some() && ec.scale.is_none() && ec.anchor == Anchor::None,
                "{e:?}"
            );
        }
        let reshow = curves_for(Event::Reshow);
        assert!(reshow.opacity.is_none() && reshow.scale.is_none() && reshow.morph.is_none());
        // The shapes: open fades in well before it has finished growing; hide and close shrink and
        // fade together; the closed window's thumbnail outlives the fade; a minimised window
        // vanishes when its scale ends.
        let open = curves_for(Event::Open);
        assert!(open.opacity.unwrap().end_ms() < open.scale.unwrap().end_ms() / 2.0);
        assert!(open.scale.unwrap().from < 0.9 && open.scale.unwrap().to == 1.0);
        let close = curves_for(Event::Close);
        assert!(close.thumbnail_blank_ms.unwrap() > close.opacity.unwrap().end_ms());
        assert!(curves_for(Event::Hide).thumbnail_blank_ms.is_none());
        let minimize = curves_for(Event::Minimize);
        assert!(minimize.vanishes_ms.unwrap() >= minimize.scale.unwrap().end_ms() - 5.0);
        assert!(
            kind_is_animated("framed")
                && kind_is_animated("dialog")
                && !kind_is_animated("popup")
                && !kind_is_animated("tool")
        );
    }
}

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
    appears_ms: None,
    morph_table: None,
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
    appears_ms: None,
    morph_table: None,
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
    appears_ms: None,
    morph_table: None,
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
    appears_ms: None,
    morph_table: None,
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
    appears_ms: Some(7.0),
    morph_table: None,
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
    appears_ms: None,
    morph_table: Some(MAXIMIZE_TABLE),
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
    appears_ms: None,
    morph_table: Some(RESTORE_DOWN_TABLE),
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
    appears_ms: None,
    morph_table: None,
};

/// The progress of a maximise (the right edge of the client area, from 1120 to 2560 px on the test machine,
/// as a fraction of its travel): the median over the 4 runs of `out/anim-maximize-framed.csv`, each run
/// lined up on its own half-way time (130.4 ms, sd 2.1) and sampled every 6 ms (every 2 ms in the knee at
/// 100 to 150 ms). Slower than the Bezier before 100 ms (10 % of the travel at 96 ms against the Bezier's
/// 17 %) and steeper in the knee.
const MAXIMIZE_TABLE: &[(f32, f32)] = &[
    (12.0, 0.0), (18.0, 0.0011), (24.0, 0.0026), (30.0, 0.0049), (36.0, 0.0077), (42.0, 0.0109),
    (48.0, 0.0155), (54.0, 0.0200), (60.0, 0.0262), (66.0, 0.0340), (72.0, 0.0426), (78.0, 0.0533),
    (84.0, 0.0661), (90.0, 0.0802), (96.0, 0.0987), (102.0, 0.1219), (104.0, 0.1298), (106.0, 0.1407),
    (108.0, 0.1538), (110.0, 0.1643), (112.0, 0.1764), (114.0, 0.1926), (116.0, 0.2103), (118.0, 0.2288),
    (120.0, 0.2524), (122.0, 0.2871), (124.0, 0.3229), (126.0, 0.3592), (128.0, 0.4158), (130.0, 0.4856),
    (132.0, 0.5504), (134.0, 0.5967), (136.0, 0.6289), (138.0, 0.6608), (140.0, 0.6897), (142.0, 0.7099),
    (144.0, 0.7305), (146.0, 0.7467), (148.0, 0.7607), (150.0, 0.7750), (156.0, 0.8130), (162.0, 0.8380),
    (168.0, 0.8600), (174.0, 0.8810), (180.0, 0.8958), (186.0, 0.9101), (192.0, 0.9228), (198.0, 0.9335),
    (204.0, 0.9437), (210.0, 0.9515), (216.0, 0.9587), (222.0, 0.9657), (228.0, 0.9711), (234.0, 0.9761),
    (240.0, 0.9805), (246.0, 0.9845), (252.0, 0.9881), (258.0, 0.9904), (264.0, 0.9927), (270.0, 0.9949),
    (276.0, 0.9965), (282.0, 0.9977), (288.0, 0.9985), (294.0, 1.0),
];

/// The same for a restore-down (`out/anim-restore-down-framed.csv`, 4 runs, half-way 132.0 ms, sd 2.3).
const RESTORE_DOWN_TABLE: &[(f32, f32)] = &[
    (12.0, 0.0), (18.0, 0.0022), (24.0, 0.0032), (30.0, 0.0048), (36.0, 0.0079), (42.0, 0.0107),
    (48.0, 0.0149), (54.0, 0.0204), (60.0, 0.0254), (66.0, 0.0323), (72.0, 0.0417), (78.0, 0.0513),
    (84.0, 0.0630), (90.0, 0.0774), (96.0, 0.0948), (102.0, 0.1223), (104.0, 0.1297), (106.0, 0.1365),
    (108.0, 0.1444), (110.0, 0.1559), (112.0, 0.1691), (114.0, 0.1822), (116.0, 0.1980), (118.0, 0.2179),
    (120.0, 0.2447), (122.0, 0.2665), (124.0, 0.2939), (126.0, 0.3288), (128.0, 0.3767), (130.0, 0.4350),
    (132.0, 0.5003), (134.0, 0.5635), (136.0, 0.6096), (138.0, 0.6474), (140.0, 0.6765), (142.0, 0.6975),
    (144.0, 0.7178), (146.0, 0.7349), (148.0, 0.7515), (150.0, 0.7666), (156.0, 0.8043), (162.0, 0.8329),
    (168.0, 0.8570), (174.0, 0.8779), (180.0, 0.8938), (186.0, 0.9086), (192.0, 0.9210), (198.0, 0.9320),
    (204.0, 0.9423), (210.0, 0.9509), (216.0, 0.9585), (222.0, 0.9664), (228.0, 0.9707), (234.0, 0.9760),
    (240.0, 0.9811), (246.0, 0.9844), (252.0, 0.9878), (258.0, 0.9909), (264.0, 0.9931), (270.0, 0.9954),
    (276.0, 0.9969), (282.0, 0.9983), (288.0, 0.9990), (294.0, 1.0000),
];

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
    fn the_morph_tables_run_from_0_to_1_and_never_back() {
        for e in [Event::Maximize, Event::RestoreDown] {
            let c = curves_for(e);
            let table = c.morph_table.expect("a table");
            assert_eq!(table.first().map(|p| p.1), Some(0.0), "{e:?}");
            assert_eq!(table.last().map(|p| p.1), Some(1.0), "{e:?}");
            assert!(table.windows(2).all(|w| w[1].0 > w[0].0 && w[1].1 >= w[0].1), "{e:?}: not monotone");
            // The table is what the morph follows, and its end is the end of the animation.
            assert_eq!(c.morph_end_ms(), table.last().map(|p| p.0));
            let steep = table.windows(2).map(|w| (w[1].1 - w[0].1) / (w[1].0 - w[0].0)).fold(0.0f32, f32::max);
            // The knee: about 7 % of the travel per ms at 130 ms (README, "LB2b-2 results").
            assert!(steep > 0.02 && steep < 0.1, "{e:?}: {steep}");
            // Half way at about 130 ms, almost nothing before 90 ms.
            assert!((c.morph_progress(130.0).unwrap() - 0.5).abs() < 0.1, "{e:?}");
            assert!(c.morph_progress(90.0).unwrap() < 0.1, "{e:?}");
        }
        // An event without a table uses its Bezier or has no morph.
        assert!(curves_for(Event::Open).morph_progress(10.0).is_none());
        assert_eq!(table_value(&[(10.0, 0.0), (20.0, 1.0)], 15.0), 0.5);
        assert_eq!(table_value(&[(10.0, 0.0), (20.0, 1.0)], 5.0), 0.0);
        assert_eq!(table_value(&[(10.0, 0.0), (20.0, 1.0)], 25.0), 1.0);
        assert_eq!(table_value(&[], 1.0), 0.0);
    }

    #[test]
    fn only_restore_waits_for_its_window_to_appear() {
        for e in Event::ALL {
            assert_eq!(curves_for(e).appears_ms.is_some(), e == Event::Restore, "{e:?}");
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

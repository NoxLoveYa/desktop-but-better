//! The measured curves of DWM's window animations, as data: one [`EventCurves`] per event.
//!
//! Every number was fitted by the spike's `--test anim-measure` from a monitor capture at the
//! compositor rate (the source CSVs and the spread are in `spikes/live-backdrop/README.md`).

use super::curves::{Anchor, Curve, Event, EventCurves};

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
pub(super) const OPEN: EventCurves = EventCurves {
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
pub(super) const HIDE: EventCurves = EventCurves {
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
pub(super) const RESHOW: EventCurves = EventCurves {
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
pub(super) const MINIMIZE: EventCurves = EventCurves {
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
pub(super) const RESTORE: EventCurves = EventCurves {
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
pub(super) const MAXIMIZE: EventCurves = EventCurves {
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
pub(super) const RESTORE_DOWN: EventCurves = EventCurves {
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
pub(super) const CLOSE: EventCurves = EventCurves {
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
    (12.0, 0.0),
    (18.0, 0.0011),
    (24.0, 0.0026),
    (30.0, 0.0049),
    (36.0, 0.0077),
    (42.0, 0.0109),
    (48.0, 0.0155),
    (54.0, 0.0200),
    (60.0, 0.0262),
    (66.0, 0.0340),
    (72.0, 0.0426),
    (78.0, 0.0533),
    (84.0, 0.0661),
    (90.0, 0.0802),
    (96.0, 0.0987),
    (102.0, 0.1219),
    (104.0, 0.1298),
    (106.0, 0.1407),
    (108.0, 0.1538),
    (110.0, 0.1643),
    (112.0, 0.1764),
    (114.0, 0.1926),
    (116.0, 0.2103),
    (118.0, 0.2288),
    (120.0, 0.2524),
    (122.0, 0.2871),
    (124.0, 0.3229),
    (126.0, 0.3592),
    (128.0, 0.4158),
    (130.0, 0.4856),
    (132.0, 0.5504),
    (134.0, 0.5967),
    (136.0, 0.6289),
    (138.0, 0.6608),
    (140.0, 0.6897),
    (142.0, 0.7099),
    (144.0, 0.7305),
    (146.0, 0.7467),
    (148.0, 0.7607),
    (150.0, 0.7750),
    (156.0, 0.8130),
    (162.0, 0.8380),
    (168.0, 0.8600),
    (174.0, 0.8810),
    (180.0, 0.8958),
    (186.0, 0.9101),
    (192.0, 0.9228),
    (198.0, 0.9335),
    (204.0, 0.9437),
    (210.0, 0.9515),
    (216.0, 0.9587),
    (222.0, 0.9657),
    (228.0, 0.9711),
    (234.0, 0.9761),
    (240.0, 0.9805),
    (246.0, 0.9845),
    (252.0, 0.9881),
    (258.0, 0.9904),
    (264.0, 0.9927),
    (270.0, 0.9949),
    (276.0, 0.9965),
    (282.0, 0.9977),
    (288.0, 0.9985),
    (294.0, 1.0),
];

/// The same for a restore-down (`out/anim-restore-down-framed.csv`, 4 runs, half-way 132.0 ms, sd 2.3).
const RESTORE_DOWN_TABLE: &[(f32, f32)] = &[
    (12.0, 0.0),
    (18.0, 0.0022),
    (24.0, 0.0032),
    (30.0, 0.0048),
    (36.0, 0.0079),
    (42.0, 0.0107),
    (48.0, 0.0149),
    (54.0, 0.0204),
    (60.0, 0.0254),
    (66.0, 0.0323),
    (72.0, 0.0417),
    (78.0, 0.0513),
    (84.0, 0.0630),
    (90.0, 0.0774),
    (96.0, 0.0948),
    (102.0, 0.1223),
    (104.0, 0.1297),
    (106.0, 0.1365),
    (108.0, 0.1444),
    (110.0, 0.1559),
    (112.0, 0.1691),
    (114.0, 0.1822),
    (116.0, 0.1980),
    (118.0, 0.2179),
    (120.0, 0.2447),
    (122.0, 0.2665),
    (124.0, 0.2939),
    (126.0, 0.3288),
    (128.0, 0.3767),
    (130.0, 0.4350),
    (132.0, 0.5003),
    (134.0, 0.5635),
    (136.0, 0.6096),
    (138.0, 0.6474),
    (140.0, 0.6765),
    (142.0, 0.6975),
    (144.0, 0.7178),
    (146.0, 0.7349),
    (148.0, 0.7515),
    (150.0, 0.7666),
    (156.0, 0.8043),
    (162.0, 0.8329),
    (168.0, 0.8570),
    (174.0, 0.8779),
    (180.0, 0.8938),
    (186.0, 0.9086),
    (192.0, 0.9210),
    (198.0, 0.9320),
    (204.0, 0.9423),
    (210.0, 0.9509),
    (216.0, 0.9585),
    (222.0, 0.9664),
    (228.0, 0.9707),
    (234.0, 0.9760),
    (240.0, 0.9811),
    (246.0, 0.9844),
    (252.0, 0.9878),
    (258.0, 0.9909),
    (264.0, 0.9931),
    (270.0, 0.9954),
    (276.0, 0.9969),
    (282.0, 0.9983),
    (288.0, 0.9990),
    (294.0, 1.0000),
];

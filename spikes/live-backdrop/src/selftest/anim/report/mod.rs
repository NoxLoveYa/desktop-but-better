//! LB2b-2: what a measured run is, the CSV it is written to, the signals (opacity, scale, position
//! over time) drawn from it, the fits of those signals and the text and Rust data they become.
//! The capture and the driver are in `anim_measure.rs`.

use std::{fmt::Write as _, fs, path::Path};

use dbb_win::backdrop::{anim::curves::Event, Rect};

use crate::measure::{
    anim_actor::WindowKind,
    anim_fit::{crossing_ms, fit_curve, progress_table, rms_of, Fit, Fixed, Spread},
    anim_trace::BoxMeasure,
};

mod signals;
mod summary;
mod text;

pub use signals::*;
pub use summary::*;
pub use text::*;

/// One compositor frame of a run.
#[derive(Clone, Copy, Debug)]
pub struct Point {
    /// Milliseconds after the Win32 call (negative: before it).
    pub t_ms: f64,
    pub win: Option<BoxMeasure>,
    pub thumb: Option<BoxMeasure>,
}

/// One event on one window: every frame from the call to the end of the recording.
#[derive(Clone, Debug)]
pub struct RunTrace {
    pub run: usize,
    /// Milliseconds from the Win32 call to the WinEvent reaching the hook thread.
    pub hook_ms: Option<f64>,
    pub hook_kind: Option<&'static str>,
    /// How long the Win32 call took to return (ms): `ShowWindow` includes the window's first paint.
    pub call_ms: f64,
    /// Client area on screen before the call and when the recording ended (`None` while minimised
    /// or gone).
    pub before: Option<Rect>,
    pub after: Option<Rect>,
    /// Length of the recording (ms): a frame arrives only when the screen changes, so the last
    /// frame is usually earlier.
    pub recorded_ms: f64,
    pub points: Vec<Point>,
    /// Whether the thumbnail was recorded for this event.
    pub thumbs: bool,
    /// `GetWindowRect` and the visible frame (`DWMWA_EXTENDED_FRAME_BOUNDS`) of the window when it
    /// is at rest (after the event for a window that arrives, before it for one that leaves), and
    /// the cursor at the call: what the scale of the animation could be anchored to.
    pub window: Option<Rect>,
    pub frame: Option<Rect>,
    pub cursor: Option<(i32, i32)>,
}

/// A measured scalar over time.
pub struct Signal {
    pub name: &'static str,
    pub unit: &'static str,
    /// `(t_ms, value)` in time order.
    pub samples: Vec<(f64, f64)>,
    /// What the signal must start and end at, where the physics says so.
    pub fixed: Fixed,
    /// Smallest change that counts as an animation (the unit of the signal).
    pub min_range: f64,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::measure::anim_trace::BoxMeasure;

    fn rect(l: i32, t: i32, r: i32, b: i32) -> Rect {
        Rect {
            left: l,
            top: t,
            right: r,
            bottom: b,
        }
    }

    fn measure(scale: f32, opacity: f32) -> BoxMeasure {
        // A 100 x 80 window scaled about its centre (50, 40).
        let (w, h) = (100.0 * scale, 80.0 * scale);
        BoxMeasure {
            left: 50.0 - w / 2.0,
            right: 50.0 + w / 2.0,
            top: 40.0 - h / 2.0,
            bottom: 40.0 + h / 2.0,
            opacity,
            rows: 5,
            cols: 5,
            clipped: [false; 4],
        }
    }

    /// An "open" run: opacity 0 -> 1 over 80 ms, scale 0.9 -> 1 over 200 ms, one frame per 4 ms.
    fn open_run(run: usize, shift_ms: f64) -> RunTrace {
        let points = (0..80)
            .map(|i| {
                let t = f64::from(i) * 4.0 + shift_ms;
                let opacity = (((t - 10.0) / 80.0).clamp(0.0, 1.0)) as f32;
                let scale = (0.9
                    + 0.1 * (1.0 - (1.0 - ((t - 10.0) / 200.0).clamp(0.0, 1.0)).powi(3)))
                    as f32;
                Point {
                    t_ms: t,
                    win: (opacity >= 0.05).then(|| measure(scale, opacity)),
                    thumb: None,
                }
            })
            .collect();
        RunTrace {
            run,
            hook_ms: Some(0.6),
            hook_kind: Some("Show"),
            call_ms: 0.4,
            before: Some(rect(0, 0, 100, 80)),
            after: Some(rect(0, 0, 100, 80)),
            recorded_ms: 400.0,
            points,
            thumbs: false,
            window: None,
            frame: None,
            cursor: None,
        }
    }

    /// A window left of the primary monitor (monitor at x -2560) hides shrinking about a point `P`; the boxes
    /// are measured in monitor-local pixels and `analyse` shifts them to screen pixels, as here.
    #[test]
    fn the_scale_anchor_is_right_on_a_monitor_at_negative_x() {
        let origin = (-2560, 0);
        let rest = rect(-1930, 400, -1830, 480);
        let (c0, p) = ((-1880.0f32, 440.0f32), (-1900.0f32, 520.0f32));
        let points = (0..20)
            .map(|i| {
                let s = 1.0 - 0.02 * (i + 1) as f32;
                let (cx, cy) = (p.0 + s * (c0.0 - p.0), p.1 + s * (c0.1 - p.1));
                let local = BoxMeasure {
                    left: cx - 50.0 * s - origin.0 as f32,
                    right: cx + 50.0 * s - origin.0 as f32,
                    top: cy - 40.0 * s - origin.1 as f32,
                    bottom: cy + 40.0 * s - origin.1 as f32,
                    opacity: 1.0,
                    rows: 5,
                    cols: 5,
                    clipped: [false; 4],
                };
                Point {
                    t_ms: f64::from(i) * 4.0,
                    win: Some(local.to_screen(origin)),
                    thumb: None,
                }
            })
            .collect();
        let t = RunTrace {
            run: 0,
            hook_ms: None,
            hook_kind: None,
            call_ms: 0.4,
            before: Some(rest),
            after: None,
            recorded_ms: 100.0,
            points,
            thumbs: false,
            window: Some(rest),
            frame: None,
            cursor: None,
        };
        let (ax, ay) = anchor_of(Event::Hide, &t).expect("an anchor");
        assert!((ax - f64::from(p.0)).abs() < 1.0 && (ay - f64::from(p.1)).abs() < 1.0, "({ax}, {ay})");
    }

    #[test]
    fn an_open_run_gives_an_opacity_and_a_scale_signal_with_the_right_ends() {
        let t = open_run(0, 0.0);
        let signals = signals_of(Event::Open, &t, false);
        let names: Vec<&str> = signals.iter().map(|s| s.name).collect();
        assert_eq!(names, ["opacity", "scale", "tx", "ty"]);
        let opacity = &signals[0];
        assert_eq!(
            (opacity.fixed.from, opacity.fixed.to),
            (Some(0.0), Some(1.0))
        );
        // Frames before the window is visible count as 0.
        assert_eq!(opacity.samples.first().unwrap().1, 0.0);
        assert!((opacity.samples.last().unwrap().1 - 1.0).abs() < 1e-6);
        let scale = &signals[1];
        assert_eq!(scale.fixed.to, Some(1.0));
        assert!(
            scale.samples.first().unwrap().1 < 1.0
                && (scale.samples.last().unwrap().1 - 1.0).abs() < 1e-3
        );
    }

    #[test]
    fn a_summary_of_open_runs_fits_the_fade_and_reports_the_spread() {
        let traces: Vec<RunTrace> = (0..5)
            .map(|i| open_run(i, f64::from(i as u32) * 0.8))
            .collect();
        let s = summarise(Event::Open, WindowKind::Framed, &traces);
        assert_eq!(s.runs, 5);
        let opacity = s.signals.iter().find(|f| f.name == "opacity").unwrap();
        assert!(opacity.animated);
        let fit = opacity.fit.expect("fit");
        assert!(fit.rms < 0.02, "rms {}", fit.rms);
        assert!(
            (fit.curve.duration_ms - 80.0).abs() < 12.0,
            "{:?}",
            fit.curve
        );
        let t50 = opacity.t50.expect("t50");
        assert_eq!(t50.n, 5);
        assert!((t50.mean - 50.0).abs() < 8.0, "{t50:?}");
        assert!(
            t50.max - t50.min < 5.0,
            "the shifted runs spread by under 4 ms: {t50:?}"
        );
        assert!(s.fade_frames.unwrap().mean > 10.0);
        assert_eq!(s.hook.unwrap().mean, 0.6);
        // The text and the Rust source name the fit.
        let text = summary_text(&s);
        assert!(
            text.contains("open / framed") && text.contains("opacity"),
            "{text}"
        );
        assert!(curves_rust(&s).contains("pub const OPEN_OPACITY: Curve"));
        assert_eq!(verdict(&s), "fade+scale");
        assert_eq!(thumb_verdict(&s), "-");
    }

    #[test]
    fn a_window_that_does_not_animate_is_reported_so() {
        // Shown at full opacity and full size in its first frame.
        let points = (0..10)
            .map(|i| Point {
                t_ms: f64::from(i) * 4.0 + 8.0,
                win: Some(measure(1.0, 1.0)),
                thumb: None,
            })
            .collect();
        let t = RunTrace {
            run: 0,
            hook_ms: None,
            hook_kind: None,
            call_ms: 0.4,
            before: Some(rect(0, 0, 100, 80)),
            after: Some(rect(0, 0, 100, 80)),
            recorded_ms: 100.0,
            points,
            thumbs: false,
            window: None,
            frame: None,
            cursor: None,
        };
        let s = summarise(Event::Reshow, WindowKind::Framed, &[t]);
        let scale = s.signals.iter().find(|f| f.name == "scale").unwrap();
        assert!(!scale.animated && scale.fit.is_none());
        assert_eq!(s.fade_frames.unwrap().mean, 0.0);
        assert_eq!(verdict(&s), "none");
    }

    #[test]
    fn the_thumbnail_life_is_the_midpoint_of_its_last_and_first_blank_frame() {
        let some = Some(measure(1.0, 1.0));
        let points = vec![
            Point {
                t_ms: 0.0,
                win: some,
                thumb: some,
            },
            Point {
                t_ms: 100.0,
                win: None,
                thumb: some,
            },
            Point {
                t_ms: 110.0,
                win: None,
                thumb: None,
            },
        ];
        let t = RunTrace {
            run: 0,
            hook_ms: None,
            hook_kind: None,
            call_ms: 0.4,
            before: None,
            after: None,
            recorded_ms: 500.0,
            points,
            thumbs: true,
            window: None,
            frame: None,
            cursor: None,
        };
        assert_eq!(thumb_life(&t), Some(105.0));
        let mut alive = t.clone();
        alive.points.pop();
        assert_eq!(thumb_life(&alive), None);
    }

    #[test]
    fn a_thumbnail_never_drawn_in_a_recorded_frame_was_gone_by_the_first_frame() {
        let none = Point {
            t_ms: 8.7,
            win: None,
            thumb: None,
        };
        let t = RunTrace {
            run: 0,
            hook_ms: None,
            hook_kind: None,
            call_ms: 0.4,
            before: None,
            after: None,
            recorded_ms: 500.0,
            points: vec![none, Point { t_ms: 12.3, ..none }],
            thumbs: true,
            window: None,
            frame: None,
            cursor: None,
        };
        assert_eq!(thumb_life(&t), Some(8.7));
        let s = summarise(Event::Hide, WindowKind::Popup, &[t]);
        assert_eq!(thumb_verdict(&s), "blank 9 ms");
    }

    #[test]
    fn a_window_that_jumps_to_its_new_rectangle_in_one_frame_is_not_a_morph() {
        // Maximise: the right edge goes from 100 to 1000 between two frames, nothing in between.
        let wide = |right: f32| BoxMeasure {
            left: 0.0,
            right,
            top: 0.0,
            bottom: 80.0,
            opacity: 1.0,
            rows: 5,
            cols: 5,
            clipped: [false; 4],
        };
        let points = (0..30)
            .map(|i| Point {
                t_ms: f64::from(i) * 3.6,
                win: Some(wide(if i < 5 { 100.0 } else { 1000.0 })),
                thumb: None,
            })
            .collect();
        let t = RunTrace {
            run: 0,
            hook_ms: None,
            hook_kind: None,
            call_ms: 0.4,
            before: Some(rect(0, 0, 100, 80)),
            after: Some(rect(0, 0, 1000, 80)),
            recorded_ms: 200.0,
            points,
            thumbs: false,
            window: None,
            frame: None,
            cursor: None,
        };
        let s = summarise(Event::Maximize, WindowKind::Popup, &[t]);
        assert_eq!(verdict(&s), "none");
        // The same edge moving over 20 frames is one.
        let points = (0..40)
            .map(|i| Point {
                t_ms: f64::from(i) * 3.6,
                win: Some(wide(100.0 + 900.0 * (f32::from(i as u8) / 39.0))),
                thumb: None,
            })
            .collect();
        let t = RunTrace {
            run: 0,
            hook_ms: None,
            hook_kind: None,
            call_ms: 0.4,
            before: Some(rect(0, 0, 100, 80)),
            after: Some(rect(0, 0, 1000, 80)),
            recorded_ms: 200.0,
            points,
            thumbs: false,
            window: None,
            frame: None,
            cursor: None,
        };
        assert_eq!(
            verdict(&summarise(Event::Maximize, WindowKind::Framed, &[t])),
            "morph"
        );
    }

    #[test]
    fn a_csv_row_per_frame_is_written() {
        let t = open_run(3, 0.0);
        let dir = std::env::temp_dir().join("live-backdrop-anim-csv-test");
        let path = write_csv(&dir, Event::Open, WindowKind::Framed, &[t], "test").expect("csv");
        let text = fs::read_to_string(&path).expect("read");
        assert!(text.starts_with("# test\n"));
        assert_eq!(text.lines().filter(|l| l.starts_with("3,")).count(), 80);
        let _ = fs::remove_dir_all(&dir);
    }
}

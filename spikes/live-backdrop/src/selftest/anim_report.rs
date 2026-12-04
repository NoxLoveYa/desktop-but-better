//! LB2b-2: what a measured run is, the CSV it is written to, the signals (opacity, scale, position
//! over time) drawn from it, the fits of those signals and the text and Rust data they become.
//! The capture and the driver are in `anim_measure.rs`.

use std::{fmt::Write as _, fs, path::Path};

use crate::{
    anim_actor::WindowKind,
    anim_curves::Event,
    anim_fit::{crossing_ms, fit_curve, progress_table, rms_of, Fit, Fixed, Spread},
    anim_trace::BoxMeasure,
    windows_set::Rect,
};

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

fn is_entering(event: Event) -> bool {
    matches!(event, Event::Open | Event::Reshow | Event::Restore)
}

fn is_morph(event: Event) -> bool {
    matches!(event, Event::Maximize | Event::RestoreDown)
}

/// Opacity below which the edges of a faded window are not trusted (the window is hardly there).
const EDGE_TRUST: f32 = 0.12;

/// The signals of one run of `event`. Scale and position are relative to the window's rest rectangle
/// (the client area before the call for a window that leaves, after it for one that arrives).
pub fn signals_of(event: Event, trace: &RunTrace, thumb: bool) -> Vec<Signal> {
    let boxes: Vec<(f64, Option<BoxMeasure>)> = trace
        .points
        .iter()
        .map(|p| (p.t_ms, if thumb { p.thumb } else { p.win }))
        .collect();
    let reference = if is_entering(event) {
        trace.after
    } else {
        trace.before
    };
    let first_seen = boxes.iter().position(|(_, b)| b.is_some());
    let last_seen = boxes.iter().rposition(|(_, b)| b.is_some());
    let mut out = Vec::new();

    if is_morph(event) {
        // The edges of the client area move from the old rectangle to the new one.
        let (Some(before), Some(after)) = (trace.before, trace.after) else {
            return out;
        };
        /// An edge of the box: its name, how to read it, and its value at the start and at the end.
        type Edge = (&'static str, fn(&BoxMeasure) -> f32, i32, i32);
        let edges: [Edge; 4] = [
            ("left", |b| b.left, before.left, after.left),
            ("right", |b| b.right, before.right, after.right),
            ("top", |b| b.top, before.top, after.top),
            ("bottom", |b| b.bottom, before.bottom, after.bottom),
        ];
        for (name, get, from, to) in edges {
            out.push(Signal {
                name,
                unit: "px",
                samples: boxes
                    .iter()
                    .filter_map(|(t, b)| b.map(|b| (*t, f64::from(get(&b)))))
                    .collect(),
                fixed: Fixed {
                    from: Some(f64::from(from)),
                    to: Some(f64::from(to)),
                    ..Fixed::default()
                },
                min_range: 3.0,
            });
        }
        return out;
    }

    // Opacity: a frame in which the window is not found counts as 0 before it first shows and after
    // it last shows (the fade has no detectable edge below the floor).
    let mut opacity: Vec<(f64, f64)> = Vec::new();
    for (i, (t, b)) in boxes.iter().enumerate() {
        match b {
            Some(b) => opacity.push((*t, f64::from(b.opacity.min(1.0)))),
            None if first_seen.is_none_or(|f| i < f) && is_entering(event) => {
                opacity.push((*t, 0.0))
            }
            None if last_seen.is_some_and(|l| i > l) && !is_entering(event) => {
                opacity.push((*t, 0.0))
            }
            None => {}
        }
    }
    let opacity_fixed = if is_entering(event) {
        Fixed {
            from: Some(0.0),
            to: Some(1.0),
            ..Fixed::default()
        }
    } else if event == Event::Minimize {
        Fixed {
            from: Some(1.0),
            ..Fixed::default()
        }
    } else {
        Fixed {
            from: Some(1.0),
            to: Some(0.0),
            ..Fixed::default()
        }
    };
    out.push(Signal {
        name: "opacity",
        unit: "",
        samples: opacity,
        fixed: opacity_fixed,
        min_range: 0.08,
    });

    let Some(rest) = reference else {
        return out;
    };
    let (rw, rh) = (f64::from(rest.width()), f64::from(rest.height()));
    let (rcx, rcy) = (
        f64::from(rest.left + rest.right) / 2.0,
        f64::from(rest.top + rest.bottom) / 2.0,
    );
    let trusted = |b: &BoxMeasure| b.opacity >= EDGE_TRUST;
    let end_pinned = is_entering(event);
    let pin = |at_rest: f64| {
        if end_pinned {
            Fixed {
                to: Some(at_rest),
                ..Fixed::default()
            }
        } else {
            Fixed {
                from: Some(at_rest),
                ..Fixed::default()
            }
        }
    };
    // Scale from the width, and the height too when its edges are both the window's own; the centre
    // from the edges that are, the vertical one from the top and the scaled height when the bottom
    // ran out of the watched area (a window flying into the taskbar).
    let scale_of = |b: &BoxMeasure| -> Option<f64> {
        if b.clipped[0] || b.clipped[1] {
            return None;
        }
        let w = f64::from(b.width()) / rw;
        Some(if b.clipped[2] || b.clipped[3] {
            w
        } else {
            (w + f64::from(b.height()) / rh) / 2.0
        })
    };
    let centre_x = |b: &BoxMeasure| -> Option<f64> {
        (!b.clipped[0] && !b.clipped[1]).then(|| f64::from(b.centre().0))
    };
    let centre_y = |b: &BoxMeasure| -> Option<f64> {
        if !b.clipped[2] && !b.clipped[3] {
            Some(f64::from(b.centre().1))
        } else if !b.clipped[2] {
            scale_of(b).map(|s| f64::from(b.top) + s * rh / 2.0)
        } else {
            None
        }
    };
    // The window is scaled about the centre of its window rectangle and moved by `t`: the client
    // box centre is `c_window + t + scale x (c_client_rest - c_window)`, which gives `t` (without a
    // window rectangle the client centre itself is taken as the scale's centre).
    let (wcx, wcy) = trace.window.map_or((rcx, rcy), centre_of);
    let series = |value: &dyn Fn(&BoxMeasure) -> Option<f64>| -> Vec<(f64, f64)> {
        boxes
            .iter()
            .filter_map(|(t, b)| b.filter(trusted).and_then(|b| value(&b)).map(|v| (*t, v)))
            .collect()
    };
    out.push(Signal {
        name: "scale",
        unit: "",
        samples: series(&scale_of),
        fixed: Fixed {
            min_value: Some(0.0),
            ..pin(1.0)
        },
        min_range: 0.01,
    });
    out.push(Signal {
        name: "tx",
        unit: "px",
        samples: series(&|b| Some(centre_x(b)? - (wcx + scale_of(b)? * (rcx - wcx)))),
        fixed: pin(0.0),
        min_range: 1.5,
    });
    out.push(Signal {
        name: "ty",
        unit: "px",
        samples: series(&|b| Some(centre_y(b)? - (wcy + scale_of(b)? * (rcy - wcy)))),
        fixed: pin(0.0),
        min_range: 1.5,
    });
    out
}

/// The point the window is scaled about, from one run of a window that scales in place (open, hide,
/// close): for every frame in which the window is clearly smaller than at rest, the centre `c` of
/// its client box and the rest centre `c0` give `anchor = c0 + (c - c0) / (1 - scale)`; the median.
/// `None` when the window never scales by more than 8 %.
pub fn anchor_of(event: Event, trace: &RunTrace) -> Option<(f64, f64)> {
    let signals = signals_of(event, trace, false);
    let find = |name: &str| signals.iter().find(|s| s.name == name);
    let (scale, tx, ty) = (find("scale")?, find("tx")?, find("ty")?);
    let rest = if is_entering(event) {
        trace.after
    } else {
        trace.before
    }?;
    let (wcx, wcy) = trace.window.map_or_else(|| centre_of(rest), centre_of);
    let by_time = |s: &Signal| -> std::collections::HashMap<u64, f64> {
        s.samples.iter().map(|&(t, v)| (t.to_bits(), v)).collect()
    };
    let (tx, ty) = (by_time(tx), by_time(ty));
    let (mut xs, mut ys) = (Vec::new(), Vec::new());
    for &(t, s) in &scale.samples {
        if let (true, Some(x), Some(y)) = (
            s < 0.985 && s > 0.15,
            tx.get(&t.to_bits()),
            ty.get(&t.to_bits()),
        ) {
            xs.push(wcx + x / (1.0 - s));
            ys.push(wcy + y / (1.0 - s));
        }
    }
    if xs.len() < 3 {
        return None;
    }
    let median = |v: &mut Vec<f64>| {
        v.sort_by(f64::total_cmp);
        v[v.len() / 2]
    };
    Some((median(&mut xs), median(&mut ys)))
}

/// The fit of one signal of one (event, kind), pooled over all runs, and how much its runs differ.
pub struct SignalFit {
    pub name: &'static str,
    pub unit: &'static str,
    pub animated: bool,
    pub range: f64,
    pub fit: Option<Fit>,
    /// The same curve against the samples as they were (not lined up run to run): the residual that
    /// includes the jitter of the animation's start.
    pub rms_unaligned: Option<f64>,
    /// Time of 10, 50 and 90 % of the way, per run (ms after the call).
    pub t10: Option<Spread>,
    pub t50: Option<Spread>,
    pub t90: Option<Spread>,
    /// The measured progress in 8 bins over the fitted animation, next to the Bezier.
    pub table: Vec<Option<f64>>,
}

pub struct Summary {
    pub event: Event,
    pub kind: WindowKind,
    pub runs: usize,
    pub signals: Vec<SignalFit>,
    pub thumb_signals: Vec<SignalFit>,
    pub hook: Option<Spread>,
    pub hook_kinds: Vec<&'static str>,
    /// How long the Win32 call took to return, per run.
    pub call: Option<Spread>,
    /// Frames per run (the recording of the run that had the most), and frames with 0.05 < opacity < 0.95.
    pub frames: Option<Spread>,
    pub fade_frames: Option<Spread>,
    /// Frames per run with the window scaled (more than 2 % off its rest size), moved (more than 1.5 px
    /// off its scaled place) or part-way between the old and the new rectangle.
    pub scale_frames: Option<Spread>,
    pub move_frames: Option<Spread>,
    pub morph_frames: Option<Spread>,
    /// First frame in which the window is seen / the thumbnail is seen (ms), per run.
    pub first_win: Option<Spread>,
    pub first_thumb: Option<Spread>,
    /// How long the thumbnail kept drawing after the call (`Some` when it went blank), per run;
    /// `thumb_blank` is the number of runs in which it went blank, `thumb_runs` the runs measured.
    pub thumb_life: Option<Spread>,
    pub thumb_blank: usize,
    pub thumb_runs: usize,
    pub recorded_ms: f64,
    /// Where the window was last seen (centre, scale) in runs of minimize.
    pub last_seen: Vec<(f64, f64, f64, f64)>,
    /// Maximize and restore-down: per run the largest one-frame step of the right edge (the moment
    /// DWM swaps the old picture for the new one) as time and size in px.
    pub jump_ms: Option<Spread>,
    pub jump_px: Option<Spread>,
    /// Per run: the point the window scaled about, with the window rectangle's centre, the visible
    /// frame's centre and the cursor of that run (for the events that scale in place).
    pub anchors: Vec<AnchorRun>,
}

/// One run's scale anchor and the candidates it is compared with (screen pixels).
#[derive(Clone, Copy, Debug)]
pub struct AnchorRun {
    pub anchor: (f64, f64),
    pub window_centre: Option<(f64, f64)>,
    pub frame_centre: Option<(f64, f64)>,
    pub cursor: Option<(f64, f64)>,
}

fn centre_of(r: Rect) -> (f64, f64) {
    (
        f64::from(r.left + r.right) / 2.0,
        f64::from(r.top + r.bottom) / 2.0,
    )
}

/// The signal every other signal of the run is timed against: the one with the cleanest start.
fn reference_signal(event: Event) -> &'static str {
    match event {
        Event::Open | Event::Reshow | Event::Hide | Event::Close => "opacity",
        Event::Minimize | Event::Restore => "scale",
        Event::Maximize | Event::RestoreDown => "right",
    }
}

/// The time shift of each run that lines it up with the others: the run's time of half-way through the
/// reference signal minus the median of those times. DWM's animation starts at the next compositor
/// frame after the call, so the start differs from run to run by up to a frame or two; aligned, the
/// pooled samples show the shape of the curve and not the jitter of its start (which is reported
/// separately, as the spread of the crossing times). Zero where a run has no crossing.
fn run_offsets(event: Event, per_run: &[Vec<Signal>]) -> Vec<f64> {
    let name = reference_signal(event);
    let find = |run: &Vec<Signal>| run.iter().position(|s| s.name == name);
    let Some(index) = per_run.iter().find_map(find) else {
        return vec![0.0; per_run.len()];
    };
    let pooled: Vec<(f64, f64)> = per_run
        .iter()
        .filter_map(|r| r.get(index))
        .flat_map(|s| s.samples.iter().copied())
        .collect();
    let Some(fit) = fit_curve(&pooled, per_run[0][index].fixed) else {
        return vec![0.0; per_run.len()];
    };
    let mid = (fit.curve.from + fit.curve.to) / 2.0;
    let half: Vec<Option<f64>> = per_run
        .iter()
        .map(|r| r.get(index).and_then(|s| crossing_ms(&s.samples, mid)))
        .collect();
    let mut known: Vec<f64> = half.iter().flatten().copied().collect();
    if known.is_empty() {
        return vec![0.0; per_run.len()];
    }
    known.sort_by(f64::total_cmp);
    let median = known[known.len() / 2];
    half.iter().map(|h| h.map_or(0.0, |h| h - median)).collect()
}

fn fit_signals(event: Event, traces: &[&RunTrace], thumb: bool) -> Vec<SignalFit> {
    let per_run: Vec<Vec<Signal>> = traces.iter().map(|t| signals_of(event, t, thumb)).collect();
    let Some(first) = per_run.first() else {
        return Vec::new();
    };
    let offsets = run_offsets(event, &per_run);
    let mut fits: Vec<SignalFit> = Vec::new();
    for (index, proto) in first.iter().enumerate() {
        let pooled = |shift: bool| -> Vec<(f64, f64)> {
            per_run
                .iter()
                .zip(&offsets)
                .filter_map(|(r, o)| r.get(index).map(|s| (s, if shift { *o } else { 0.0 })))
                .flat_map(|(s, o)| s.samples.iter().map(move |&(t, v)| (t - o, v)))
                .collect()
        };
        let (raw, aligned) = (pooled(false), pooled(true));
        let (lo, hi) = raw
            .iter()
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), s| {
                (lo.min(s.1), hi.max(s.1))
            });
        let range = if raw.is_empty() { 0.0 } else { hi - lo };
        let animated = range >= proto.min_range;
        let fit = if animated {
            fit_curve(&aligned, proto.fixed)
        } else {
            None
        };
        let mut crossings = [Vec::new(), Vec::new(), Vec::new()];
        if let Some(f) = fit {
            for run in &per_run {
                if let Some(s) = run.get(index) {
                    for (slot, p) in crossings.iter_mut().zip([0.1, 0.5, 0.9]) {
                        if let Some(t) =
                            crossing_ms(&s.samples, f.curve.from + p * (f.curve.to - f.curve.from))
                        {
                            slot.push(t);
                        }
                    }
                }
            }
        }
        let table = fit.map_or_else(Vec::new, |f| progress_table(&aligned, &f.curve, 8));
        fits.push(SignalFit {
            name: proto.name,
            unit: proto.unit,
            animated,
            range,
            rms_unaligned: fit.map(|f| rms_of(&f.curve, &raw)),
            fit,
            t10: Spread::of(&crossings[0]),
            t50: Spread::of(&crossings[1]),
            t90: Spread::of(&crossings[2]),
            table,
        });
    }
    fits
}
/// The thumbnail's life in one run: `Some(ms)` when it went blank (the time half-way between the last
/// frame that drew it and the first frame that did not; when no frame drew it at all, the time of the first
/// frame, an upper bound), `None` when it was still drawn in the last frame.
fn thumb_life(trace: &RunTrace) -> Option<f64> {
    // Never drawn in any recorded frame: it was gone by the first frame (an upper bound).
    let Some(last_present) = trace.points.iter().rposition(|p| p.thumb.is_some()) else {
        return trace.points.first().map(|p| p.t_ms);
    };
    let absent_after = trace.points.get(last_present + 1)?;
    Some((trace.points[last_present].t_ms + absent_after.t_ms) / 2.0)
}

/// How many frames of one run show the window scaled, moved or part-way between two rectangles:
/// `(scale, move, morph)`. A change that happens in one frame is no animation.
fn motion_counts(event: Event, trace: &RunTrace) -> (usize, usize, usize) {
    let signals = signals_of(event, trace, false);
    let find = |name: &str| signals.iter().find(|s| s.name == name);
    let scale = find("scale").map_or(0, |s| {
        s.samples
            .iter()
            .filter(|(_, v)| (v - 1.0).abs() > 0.02)
            .count()
    });
    let moved = find("tx").zip(find("ty")).map_or(0, |(x, y)| {
        let far = |s: &Signal| s.samples.iter().filter(|(_, v)| v.abs() > 1.5).count();
        far(x).max(far(y))
    });
    let morph = find("right").map_or(0, |s| match (s.fixed.from, s.fixed.to) {
        (Some(from), Some(to)) if (to - from).abs() > 1.0 => s
            .samples
            .iter()
            .filter(|(_, v)| (0.05..0.95).contains(&((v - from) / (to - from))))
            .count(),
        _ => 0,
    });
    (scale, moved, morph)
}

/// The largest change of the right edge between two consecutive frames of a run: `(time of the later
/// frame, px)`.
fn biggest_step(trace: &RunTrace) -> Option<(f64, f64)> {
    trace
        .points
        .windows(2)
        .filter_map(|w| {
            Some((
                w[1].t_ms,
                f64::from((w[1].win?.right - w[0].win?.right).abs()),
            ))
        })
        .max_by(|a, b| a.1.total_cmp(&b.1))
}

pub fn summarise(event: Event, kind: WindowKind, traces: &[RunTrace]) -> Summary {
    let refs: Vec<&RunTrace> = traces.iter().filter(|t| !t.points.is_empty()).collect();
    let hook: Vec<f64> = refs.iter().filter_map(|t| t.hook_ms).collect();
    let mut hook_kinds: Vec<&'static str> = refs.iter().filter_map(|t| t.hook_kind).collect();
    hook_kinds.sort_unstable();
    hook_kinds.dedup();
    let frames: Vec<f64> = refs.iter().map(|t| t.points.len() as f64).collect();
    let fade: Vec<f64> = refs
        .iter()
        .map(|t| {
            t.points
                .iter()
                .filter(|p| p.win.is_some_and(|b| b.opacity > 0.05 && b.opacity < 0.95))
                .count() as f64
        })
        .collect();
    let first = |thumb: bool| -> Vec<f64> {
        refs.iter()
            .filter_map(|t| {
                t.points
                    .iter()
                    .find(|p| if thumb { p.thumb } else { p.win }.is_some())
                    .map(|p| p.t_ms)
            })
            .collect()
    };
    let thumb_runs: Vec<&&RunTrace> = refs.iter().filter(|t| t.thumbs).collect();
    let life: Vec<f64> = thumb_runs.iter().filter_map(|t| thumb_life(t)).collect();
    let motion: Vec<(usize, usize, usize)> = refs.iter().map(|t| motion_counts(event, t)).collect();
    let jumps: Vec<(f64, f64)> = if is_morph(event) {
        refs.iter().filter_map(|t| biggest_step(t)).collect()
    } else {
        Vec::new()
    };
    let last_seen = if event == Event::Minimize {
        refs.iter()
            .filter_map(|t| {
                let b = t.points.iter().rev().find_map(|p| {
                    p.win.filter(|b| {
                        b.opacity >= EDGE_TRUST && !b.clipped[0] && !b.clipped[1] && !b.clipped[2]
                    })
                })?;
                let rest = t.before?;
                let scale = f64::from(b.width()) / f64::from(rest.width());
                Some((
                    f64::from(b.centre().0),
                    f64::from(b.top) + scale * f64::from(rest.height()) / 2.0,
                    scale,
                    f64::from(b.opacity),
                ))
            })
            .collect()
    } else {
        Vec::new()
    };
    Summary {
        event,
        kind,
        runs: refs.len(),
        signals: fit_signals(event, &refs, false),
        thumb_signals: if thumb_runs.is_empty() {
            Vec::new()
        } else {
            fit_signals(
                event,
                &thumb_runs.iter().map(|t| **t).collect::<Vec<_>>(),
                true,
            )
        },
        hook: Spread::of(&hook),
        hook_kinds,
        call: Spread::of(&refs.iter().map(|t| t.call_ms).collect::<Vec<_>>()),
        frames: Spread::of(&frames),
        fade_frames: Spread::of(&fade),
        scale_frames: Spread::of(&motion.iter().map(|m| m.0 as f64).collect::<Vec<_>>()),
        move_frames: Spread::of(&motion.iter().map(|m| m.1 as f64).collect::<Vec<_>>()),
        morph_frames: Spread::of(&motion.iter().map(|m| m.2 as f64).collect::<Vec<_>>()),
        first_win: Spread::of(&first(false)),
        first_thumb: Spread::of(&first(true)),
        thumb_life: Spread::of(&life),
        thumb_blank: life.len(),
        thumb_runs: thumb_runs.len(),
        recorded_ms: refs.iter().map(|t| t.recorded_ms).fold(0.0, f64::max),
        last_seen,
        jump_ms: Spread::of(&jumps.iter().map(|j| j.0).collect::<Vec<_>>()),
        jump_px: Spread::of(&jumps.iter().map(|j| j.1).collect::<Vec<_>>()),
        anchors: refs
            .iter()
            .filter_map(|t| {
                anchor_of(event, t).map(|anchor| AnchorRun {
                    anchor,
                    window_centre: t.window.map(centre_of),
                    frame_centre: t.frame.map(centre_of),
                    cursor: t.cursor.map(|c| (f64::from(c.0), f64::from(c.1))),
                })
            })
            .collect(),
    }
}

/// One cell of the animation matrix: what DWM did on screen (`none` = the window appeared,
/// disappeared or jumped in one frame): `fade` when frames between 5 % and 95 % opacity were seen,
/// `scale`, `slide`, `morph` for a window rectangle that moved.
pub fn verdict(s: &Summary) -> String {
    let frames = |v: &Option<Spread>| v.is_some_and(|v| v.mean >= 4.0);
    let mut parts = Vec::new();
    if s.fade_frames.is_some_and(|f| f.mean >= 3.0) {
        parts.push("fade");
    }
    if frames(&s.scale_frames) {
        parts.push("scale");
    } else if frames(&s.move_frames) {
        parts.push("slide");
    }
    if frames(&s.morph_frames) {
        parts.push("morph");
    }
    if parts.is_empty() {
        "none".to_string()
    } else {
        parts.join("+")
    }
}
/// How the thumbnail of the window behaved: `drawn` (still drawn at the end of the recording), or the
/// time it went blank.
pub fn thumb_verdict(s: &Summary) -> String {
    match (s.thumb_runs, s.thumb_blank, s.thumb_life) {
        (0, ..) => "-".to_string(),
        (_, 0, _) => "drawn".to_string(),
        (n, blank, Some(life)) if blank == n => format!("blank {:.0} ms", life.mean),
        (n, blank, Some(life)) => format!("blank {:.0} ms in {blank}/{n}", life.mean),
        _ => "?".to_string(),
    }
}

fn spread_text(s: &Option<Spread>, unit: &str) -> String {
    s.map_or("-".to_string(), |s| {
        format!(
            "{:.1}{unit} +-{:.1} [{:.1}..{:.1}] (n={})",
            s.mean, s.sd, s.min, s.max, s.n
        )
    })
}

fn fit_text(f: &SignalFit) -> String {
    let mut s = String::new();
    if !f.animated {
        let _ = write!(
            s,
            "{:<8} no animation (range {:.3}{})",
            f.name, f.range, f.unit
        );
        return s;
    }
    let Some(fit) = f.fit else {
        let _ = write!(
            s,
            "{:<8} animated (range {:.3}{}) but too few samples to fit",
            f.name, f.range, f.unit
        );
        return s;
    };
    let c = fit.curve;
    let _ = write!(
        s,
        "{:<8} {:.3} -> {:.3}{} delay {:.1} ms duration {:.1} ms bezier({:.2}, {:.2}, {:.2}, {:.2}) rms {:.4}{} (unaligned {:.4}{}) over {} samples; t10 {}; t50 {}; t90 {}",
        f.name,
        c.from,
        c.to,
        f.unit,
        c.delay_ms,
        c.duration_ms,
        c.bezier[0],
        c.bezier[1],
        c.bezier[2],
        c.bezier[3],
        fit.rms,
        f.unit,
        f.rms_unaligned.unwrap_or(fit.rms),
        f.unit,
        fit.samples,
        spread_text(&f.t10, " ms"),
        spread_text(&f.t50, " ms"),
        spread_text(&f.t90, " ms"),
    );
    if f.table.iter().any(Option::is_some) {
        let t: Vec<String> = f
            .table
            .iter()
            .map(|v| v.map_or("-".to_string(), |v| format!("{v:.2}")))
            .collect();
        let _ = write!(
            s,
            "\n             measured progress in 8 bins: {}",
            t.join(" ")
        );
    }
    s
}

/// The text of one summary (the log and `anim-curves.txt`).
pub fn summary_text(s: &Summary) -> String {
    let mut out = String::new();
    let _ = writeln!(
        out,
        "{} / {}: {} runs; frames per run {}; frames mid-fade {}; first seen {}; WinEvent after the call {} ({}); the call took {}",
        s.event.name(),
        s.kind.name(),
        s.runs,
        spread_text(&s.frames, ""),
        spread_text(&s.fade_frames, ""),
        spread_text(&s.first_win, " ms"),
        spread_text(&s.hook, " ms"),
        s.hook_kinds.join(", "),
        spread_text(&s.call, " ms")
    );
    for f in &s.signals {
        let _ = writeln!(out, "    {}", fit_text(f));
    }
    if s.thumb_runs > 0 {
        let _ = writeln!(
            out,
            "    thumbnail: first drawn {}; went blank in {} of {} runs{}",
            spread_text(&s.first_thumb, " ms"),
            s.thumb_blank,
            s.thumb_runs,
            if s.thumb_blank > 0 {
                format!(", after {}", spread_text(&s.thumb_life, " ms"))
            } else {
                format!(
                    ", still drawn when the recording ended ({:.0} ms)",
                    s.recorded_ms
                )
            }
        );
        for f in &s.thumb_signals {
            let _ = writeln!(out, "      thumbnail {}", fit_text(f));
        }
    }
    if s.jump_ms.is_some() {
        let _ = writeln!(
            out,
            "    largest one-frame step of the right edge: {} at {}",
            spread_text(&s.jump_px, " px"),
            spread_text(&s.jump_ms, " ms")
        );
    }
    if s.anchors.len() >= 2 {
        let spread = |f: &dyn Fn(&AnchorRun) -> Option<f64>| {
            Spread::of(&s.anchors.iter().filter_map(f).collect::<Vec<_>>())
        };
        let show = |v: Option<Spread>| {
            v.map_or("-".to_string(), |v| format!("{:.1} +-{:.2}", v.mean, v.sd))
        };
        let _ = writeln!(
            out,
            "    scale anchor over {} runs: absolute ({}, {}); offset from the window rect centre ({}, {}) px",
            s.anchors.len(),
            show(spread(&|a| Some(a.anchor.0))),
            show(spread(&|a| Some(a.anchor.1))),
            show(spread(&|a| a.window_centre.map(|c| a.anchor.0 - c.0))),
            show(spread(&|a| a.window_centre.map(|c| a.anchor.1 - c.1))),
        );
    }
    for (i, a) in s.anchors.iter().enumerate().take(2) {
        let p = |v: Option<(f64, f64)>| {
            v.map_or("-".to_string(), |v| format!("({:.0}, {:.0})", v.0, v.1))
        };
        let _ = writeln!(
            out,
            "    scale anchor run {i}: ({:.1}, {:.1}); window rect centre {}, visible frame centre {}, cursor {}",
            a.anchor.0,
            a.anchor.1,
            p(a.window_centre),
            p(a.frame_centre),
            p(a.cursor)
        );
    }
    if !s.last_seen.is_empty() {
        let mean = |i: usize| {
            s.last_seen
                .iter()
                .map(|v| [v.0, v.1, v.2, v.3][i])
                .sum::<f64>()
                / s.last_seen.len() as f64
        };
        let _ = writeln!(
            out,
            "    last seen (mean of {} runs): centre ({:.0}, {:.0}), scale {:.3}, opacity {:.2}",
            s.last_seen.len(),
            mean(0),
            mean(1),
            mean(2),
            mean(3)
        );
    }
    out
}

fn opt(v: Option<f32>) -> String {
    v.map_or(String::new(), |v| format!("{v:.2}"))
}

/// One CSV per (event, kind): one row per compositor frame of every run.
pub fn write_csv(
    dir: &Path,
    event: Event,
    kind: WindowKind,
    traces: &[RunTrace],
    header: &str,
) -> Result<std::path::PathBuf, String> {
    let _ = fs::create_dir_all(dir);
    let path = dir.join(format!("anim-{}-{}.csv", event.name(), kind.name()));
    let mut out = String::new();
    let _ = writeln!(out, "# {header}");
    let _ = writeln!(out, "# t_ms: after the Win32 call, on the clock of the capture frames; edges are the client area, monitor pixels");
    out.push_str("run,t_ms,win,left,right,top,bottom,opacity,thumb,t_left,t_right,t_top,t_bottom,t_opacity\n");
    for trace in traces {
        for p in &trace.points {
            let w = p.win;
            let t = p.thumb;
            let _ = writeln!(
                out,
                "{},{:.2},{},{},{},{},{},{},{},{},{},{},{},{}",
                trace.run,
                p.t_ms,
                u8::from(w.is_some()),
                opt(w.map(|b| b.left)),
                opt(w.map(|b| b.right)),
                opt(w.map(|b| b.top)),
                opt(w.map(|b| b.bottom)),
                opt(w.map(|b| b.opacity)),
                u8::from(t.is_some()),
                opt(t.map(|b| b.left)),
                opt(t.map(|b| b.right)),
                opt(t.map(|b| b.top)),
                opt(t.map(|b| b.bottom)),
                opt(t.map(|b| b.opacity)),
            );
        }
    }
    fs::write(&path, out).map_err(|e| format!("write {}: {e}", path.display()))?;
    Ok(path)
}

/// The fitted curves of a summary as Rust source for `anim_curves.rs`, one constant per fitted signal.
pub fn curves_rust(s: &Summary) -> String {
    let mut out = String::new();
    for f in &s.signals {
        let Some(fit) = f.fit.filter(|_| f.animated) else {
            continue;
        };
        let c = fit.curve;
        let name = format!("{}_{}", s.event.name().replace('-', "_"), f.name).to_uppercase();
        let _ = writeln!(
            out,
            "// {} / {}: rms {:.4}{} over {} samples\npub const {name}: Curve = Curve {{ from: {:.4}, to: {:.4}, delay_ms: {:.1}, duration_ms: {:.1}, bezier: [{:.3}, {:.3}, {:.3}, {:.3}] }};",
            s.event.name(),
            s.kind.name(),
            fit.rms,
            f.unit,
            fit.samples,
            c.from,
            c.to,
            c.delay_ms,
            c.duration_ms,
            c.bezier[0],
            c.bezier[1],
            c.bezier[2],
            c.bezier[3]
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::anim_trace::BoxMeasure;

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

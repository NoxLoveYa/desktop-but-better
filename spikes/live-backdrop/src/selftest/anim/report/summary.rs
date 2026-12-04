//! The fit of the signals of a chain of runs and the summary the verdict reads.

use super::*;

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

pub(super) fn centre_of(r: Rect) -> (f64, f64) {
    (
        f64::from(r.left + r.right) / 2.0,
        f64::from(r.top + r.bottom) / 2.0,
    )
}

/// The signal every other signal of the run is timed against: the one with the cleanest start.
pub(super) fn reference_signal(event: Event) -> &'static str {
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
pub(super) fn run_offsets(event: Event, per_run: &[Vec<Signal>]) -> Vec<f64> {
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

pub(super) fn fit_signals(event: Event, traces: &[&RunTrace], thumb: bool) -> Vec<SignalFit> {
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
pub(super) fn thumb_life(trace: &RunTrace) -> Option<f64> {
    // Never drawn in any recorded frame: it was gone by the first frame (an upper bound).
    let Some(last_present) = trace.points.iter().rposition(|p| p.thumb.is_some()) else {
        return trace.points.first().map(|p| p.t_ms);
    };
    let absent_after = trace.points.get(last_present + 1)?;
    Some((trace.points[last_present].t_ms + absent_after.t_ms) / 2.0)
}

/// How many frames of one run show the window scaled, moved or part-way between two rectangles:
/// `(scale, move, morph)`. A change that happens in one frame is no animation.
pub(super) fn motion_counts(event: Event, trace: &RunTrace) -> (usize, usize, usize) {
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
pub(super) fn biggest_step(trace: &RunTrace) -> Option<(f64, f64)> {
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

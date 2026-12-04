//! LB2b-2: fitting a measured animation signal (opacity, scale, an edge position over time) with
//! the curve the animator will play: a start value, an end value, a delay, a duration and one
//! cubic Bezier easing in between (`cubic-bezier(x1, y1, x2, y2)` as in CSS and in Windows'
//! motion guidance). Pure, unit-tested on synthetic data.
//!
//! The fit is a Nelder-Mead search over the free parameters (the rest are fixed by the caller: an
//! opacity fade ends at 0 or 1, and so on), started from five easings and a delay and duration
//! read off the data. The Bezier is evaluated through a lookup table so a fit stays cheap in a
//! debug build.

/// Samples of the Bezier lookup table (`x` from 0 to 1).
const TABLE: usize = 129;

/// A cubic Bezier easing with the end points (0, 0) and (1, 1).
#[derive(Clone, Debug)]
pub struct Easing {
    /// `y` at `x = i / (TABLE - 1)`.
    y: Vec<f64>,
}

fn bezier_axis(p1: f64, p2: f64, tau: f64) -> f64 {
    let s = 1.0 - tau;
    3.0 * s * s * tau * p1 + 3.0 * s * tau * tau * p2 + tau * tau * tau
}

impl Easing {
    /// `c` is `[x1, y1, x2, y2]`; `x1` and `x2` are taken as given (callers keep them in 0..=1,
    /// which makes `x(tau)` monotone).
    pub fn new(c: [f64; 4]) -> Self {
        // Walk tau in fine steps and read y where x crosses each table abscissa.
        const STEPS: usize = 512;
        let mut y = vec![1.0; TABLE];
        let (mut k, mut px, mut py) = (0usize, 0.0f64, 0.0f64);
        y[0] = 0.0;
        for s in 1..=STEPS {
            let tau = s as f64 / STEPS as f64;
            let (x, yy) = (bezier_axis(c[0], c[2], tau), bezier_axis(c[1], c[3], tau));
            while k + 1 < TABLE && (k + 1) as f64 / (TABLE - 1) as f64 <= x {
                k += 1;
                let target = k as f64 / (TABLE - 1) as f64;
                let f = if x > px {
                    (target - px) / (x - px)
                } else {
                    1.0
                };
                y[k] = py + f * (yy - py);
            }
            (px, py) = (x, yy);
        }
        Self { y }
    }

    /// Progress at normalised time `u` (clamped to 0..=1).
    pub fn at(&self, u: f64) -> f64 {
        let pos = u.clamp(0.0, 1.0) * (TABLE - 1) as f64;
        let i = (pos as usize).min(TABLE - 2);
        let f = pos - i as f64;
        self.y[i] + f * (self.y[i + 1] - self.y[i])
    }
}

/// An animated value: `from` until `delay_ms`, then `from -> to` over `duration_ms` along the
/// easing, then `to`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Curve {
    pub from: f64,
    pub to: f64,
    pub delay_ms: f64,
    pub duration_ms: f64,
    pub bezier: [f64; 4],
}

impl Curve {
    pub fn value_at(&self, easing: &Easing, t_ms: f64) -> f64 {
        let u = (t_ms - self.delay_ms) / self.duration_ms.max(1e-6);
        self.from + (self.to - self.from) * easing.at(u)
    }
}

/// Parameters the caller pins; the others are fitted.
#[derive(Clone, Copy, Debug, Default)]
pub struct Fixed {
    pub from: Option<f64>,
    pub to: Option<f64>,
    pub delay: Option<f64>,
    pub duration: Option<f64>,
    /// A floor for a fitted `from` or `to` (a scale cannot be below 0).
    pub min_value: Option<f64>,
}

#[derive(Clone, Copy, Debug)]
pub struct Fit {
    pub curve: Curve,
    /// Root mean square of the residuals, in the unit of the signal.
    pub rms: f64,
    pub samples: usize,
}

/// Where the parameters sit in the search vector: only the free ones are in it.
struct Layout {
    fixed: Fixed,
    from: f64,
    to: f64,
    delay: f64,
    duration: f64,
}

impl Layout {
    fn decode(&self, p: &[f64]) -> Curve {
        let mut it = p.iter().copied();
        let floor = self.fixed.min_value.unwrap_or(f64::NEG_INFINITY);
        let from = self
            .fixed
            .from
            .unwrap_or_else(|| it.next().unwrap_or(self.from).max(floor));
        let to = self
            .fixed
            .to
            .unwrap_or_else(|| it.next().unwrap_or(self.to).max(floor));
        let delay = self
            .fixed
            .delay
            .unwrap_or_else(|| it.next().unwrap_or(self.delay))
            .max(0.0);
        let duration = self
            .fixed
            .duration
            .unwrap_or_else(|| it.next().unwrap_or(self.duration))
            .max(4.0);
        // Control points in the unit square: the curve is monotone (no overshoot, no undershoot).
        let bez = [
            it.next().unwrap_or(0.0).clamp(0.0, 1.0),
            it.next().unwrap_or(0.0).clamp(0.0, 1.0),
            it.next().unwrap_or(1.0).clamp(0.0, 1.0),
            it.next().unwrap_or(1.0).clamp(0.0, 1.0),
        ];
        Curve {
            from,
            to,
            delay_ms: delay,
            duration_ms: duration,
            bezier: bez,
        }
    }
}

/// Nelder-Mead minimisation (reflection 1, expansion 2, contraction 0.5, shrink 0.5).
fn minimise(
    f: &dyn Fn(&[f64]) -> f64,
    start: &[f64],
    steps: &[f64],
    iterations: usize,
) -> (Vec<f64>, f64) {
    let n = start.len();
    let mut simplex: Vec<(Vec<f64>, f64)> = Vec::with_capacity(n + 1);
    simplex.push((start.to_vec(), f(start)));
    for i in 0..n {
        let mut p = start.to_vec();
        p[i] += steps[i];
        let v = f(&p);
        simplex.push((p, v));
    }
    for _ in 0..iterations {
        simplex.sort_by(|a, b| a.1.total_cmp(&b.1));
        if (simplex[n].1 - simplex[0].1).abs() < 1e-14 {
            break;
        }
        let centroid: Vec<f64> = (0..n)
            .map(|d| simplex[..n].iter().map(|(p, _)| p[d]).sum::<f64>() / n as f64)
            .collect();
        let along = |t: f64| -> Vec<f64> {
            (0..n)
                .map(|d| centroid[d] + t * (simplex[n].0[d] - centroid[d]))
                .collect()
        };
        let reflected = along(-1.0);
        let fr = f(&reflected);
        if fr < simplex[0].1 {
            let expanded = along(-2.0);
            let fe = f(&expanded);
            simplex[n] = if fe < fr {
                (expanded, fe)
            } else {
                (reflected, fr)
            };
        } else if fr < simplex[n - 1].1 {
            simplex[n] = (reflected, fr);
        } else {
            let contracted = if fr < simplex[n].1 {
                along(-0.5)
            } else {
                along(0.5)
            };
            let fc = f(&contracted);
            if fc < simplex[n].1.min(fr) {
                simplex[n] = (contracted, fc);
            } else {
                let best = simplex[0].0.clone();
                for entry in simplex.iter_mut().skip(1) {
                    for d in 0..n {
                        entry.0[d] = best[d] + 0.5 * (entry.0[d] - best[d]);
                    }
                    entry.1 = f(&entry.0);
                }
            }
        }
    }
    simplex.sort_by(|a, b| a.1.total_cmp(&b.1));
    simplex.swap_remove(0)
}

fn med(values: &[f64]) -> f64 {
    let mut v = values.to_vec();
    v.sort_by(f64::total_cmp);
    v[v.len() / 2]
}

/// The first time (ms, interpolated between two samples) the series, taken in order of time,
/// crosses `level` going from the side it starts on; `None` when it never does.
pub fn crossing_ms(series: &[(f64, f64)], level: f64) -> Option<f64> {
    let side = series.first()?.1 < level;
    series.windows(2).find_map(|w| {
        let ((t0, v0), (t1, v1)) = (w[0], w[1]);
        ((v1 < level) != side && (v0 < level) == side)
            .then(|| t0 + (t1 - t0) * (level - v0) / (v1 - v0))
    })
}

/// Fits `samples` (`(t_ms, value)`, any order) with a [`Curve`]; `None` when there are fewer than
/// 6 samples.
pub fn fit_curve(samples: &[(f64, f64)], fixed: Fixed) -> Option<Fit> {
    if samples.len() < 6 {
        return None;
    }
    let mut sorted = samples.to_vec();
    sorted.sort_by(|a, b| a.0.total_cmp(&b.0));
    let head: Vec<f64> = sorted.iter().take(3).map(|s| s.1).collect();
    let tail: Vec<f64> = sorted.iter().rev().take(3).map(|s| s.1).collect();
    let from0 = fixed.from.unwrap_or_else(|| med(&head));
    let to0 = fixed.to.unwrap_or_else(|| med(&tail));
    // Delay and duration read off the data: the first time the value is 5 % of the way from `from`
    // to `to`, and the last time it is within 95 %.
    let span = to0 - from0;
    let progress = |v: f64| {
        if span.abs() < 1e-9 {
            1.0
        } else {
            (v - from0) / span
        }
    };
    let first_moving = sorted
        .iter()
        .find(|s| progress(s.1) > 0.05)
        .map_or(sorted[0].0, |s| s.0);
    let settled = sorted
        .iter()
        .find(|s| progress(s.1) > 0.95)
        .map_or(sorted[sorted.len() - 1].0, |s| s.0);
    let layout = Layout {
        fixed,
        from: from0,
        to: to0,
        delay: first_moving - 0.1 * (settled - first_moving).max(8.0),
        duration: ((settled - first_moving) * 1.15).max(12.0),
    };
    let free_from = fixed.from.is_none();
    let free_to = fixed.to.is_none();
    let free_delay = fixed.delay.is_none();
    let free_duration = fixed.duration.is_none();
    let scale = span.abs().max(1e-6);
    let cost = |p: &[f64]| -> f64 {
        let curve = layout.decode(p);
        let easing = Easing::new(curve.bezier);
        let sse: f64 = samples
            .iter()
            .map(|&(t, v)| (v - curve.value_at(&easing, t)).powi(2))
            .sum();
        // A mild pull of the control points into the usual range keeps the search from wandering.
        sse + 1e-6
            * scale
            * scale
            * p.iter()
                .rev()
                .take(4)
                .map(|v| (v - 0.5).powi(2))
                .sum::<f64>()
    };
    let presets: [[f64; 4]; 5] = [
        [0.33, 0.33, 0.67, 0.67],
        [0.0, 0.0, 0.0, 1.0],
        [1.0, 0.0, 1.0, 1.0],
        [0.42, 0.0, 0.58, 1.0],
        [0.25, 0.1, 0.25, 1.0],
    ];
    let mut best: Option<(Vec<f64>, f64)> = None;
    for preset in presets {
        let mut start = Vec::new();
        let mut steps = Vec::new();
        if free_from {
            start.push(from0);
            steps.push(0.05 * scale);
        }
        if free_to {
            start.push(to0);
            steps.push(0.05 * scale);
        }
        if free_delay {
            start.push(layout.delay);
            steps.push(0.1 * layout.duration);
        }
        if free_duration {
            start.push(layout.duration);
            steps.push(0.15 * layout.duration);
        }
        start.extend(preset);
        steps.extend([0.1; 4]);
        let found = minimise(&cost, &start, &steps, 350);
        if best.as_ref().is_none_or(|b| found.1 < b.1) {
            best = Some(found);
        }
    }
    let (p, _) = best?;
    let curve = layout.decode(&p);
    let easing = Easing::new(curve.bezier);
    let sse: f64 = samples
        .iter()
        .map(|&(t, v)| (v - curve.value_at(&easing, t)).powi(2))
        .sum();
    Some(Fit {
        curve,
        rms: (sse / samples.len() as f64).sqrt(),
        samples: samples.len(),
    })
}

/// Root mean square of the residuals of `samples` against `curve`.
pub fn rms_of(curve: &Curve, samples: &[(f64, f64)]) -> f64 {
    if samples.is_empty() {
        return 0.0;
    }
    let easing = Easing::new(curve.bezier);
    let sse: f64 = samples
        .iter()
        .map(|&(t, v)| (v - curve.value_at(&easing, t)).powi(2))
        .sum();
    (sse / samples.len() as f64).sqrt()
}

/// The measured progress against the fitted time axis: `bins` medians of `(v - from) / (to - from)`
/// for `u` from 0 to 1 over the animation (`u = (t - delay) / duration`), for the log next to the
/// Bezier (a table the animator could use instead when the Bezier fits badly). `None` entries have
/// no sample in the bin.
pub fn progress_table(samples: &[(f64, f64)], curve: &Curve, bins: usize) -> Vec<Option<f64>> {
    let span = curve.to - curve.from;
    let mut buckets: Vec<Vec<f64>> = vec![Vec::new(); bins];
    for &(t, v) in samples {
        let u = (t - curve.delay_ms) / curve.duration_ms;
        if (0.0..1.0).contains(&u) && span.abs() > 1e-9 {
            buckets[(u * bins as f64) as usize].push((v - curve.from) / span);
        }
    }
    buckets
        .iter()
        .map(|b| (!b.is_empty()).then(|| med(b)))
        .collect()
}

/// Mean, standard deviation (population), minimum and maximum of a set of values.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spread {
    pub n: usize,
    pub mean: f64,
    pub sd: f64,
    pub min: f64,
    pub max: f64,
}

impl Spread {
    pub fn of(values: &[f64]) -> Option<Self> {
        if values.is_empty() {
            return None;
        }
        let n = values.len() as f64;
        let mean = values.iter().sum::<f64>() / n;
        let sd = (values.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / n).sqrt();
        Some(Self {
            n: values.len(),
            mean,
            sd,
            min: values.iter().copied().fold(f64::INFINITY, f64::min),
            max: values.iter().copied().fold(f64::NEG_INFINITY, f64::max),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_standard_easings_have_the_known_shape() {
        let linear = Easing::new([1.0 / 3.0, 1.0 / 3.0, 2.0 / 3.0, 2.0 / 3.0]);
        for u in [0.0, 0.25, 0.5, 0.9, 1.0] {
            assert!((linear.at(u) - u).abs() < 0.01, "{u}");
        }
        // Fast out, slow in: cubic-bezier(0, 0, 0, 1) is most of the way early.
        let out = Easing::new([0.0, 0.0, 0.0, 1.0]);
        assert!(
            out.at(0.25) > 0.65 && out.at(0.5) > 0.85 && out.at(1.0) == 1.0 && out.at(0.0) == 0.0
        );
        // Slow out, fast in: cubic-bezier(1, 0, 1, 1) is late.
        let accel = Easing::new([1.0, 0.0, 1.0, 1.0]);
        assert!(accel.at(0.5) < 0.15 && accel.at(0.9) < 0.6);
        // Monotone in between.
        let ease = Easing::new([0.42, 0.0, 0.58, 1.0]);
        let mut last = 0.0;
        for i in 0..=100 {
            let v = ease.at(i as f64 / 100.0);
            assert!(v >= last - 1e-9);
            last = v;
        }
    }

    #[test]
    fn a_curve_holds_its_ends_and_runs_between() {
        let c = Curve {
            from: 0.89,
            to: 1.0,
            delay_ms: 10.0,
            duration_ms: 200.0,
            bezier: [0.0, 0.0, 0.0, 1.0],
        };
        let e = Easing::new(c.bezier);
        assert_eq!(c.value_at(&e, -50.0), 0.89);
        assert_eq!(c.value_at(&e, 10.0), 0.89);
        assert!((c.value_at(&e, 210.0) - 1.0).abs() < 1e-12);
        assert_eq!(c.value_at(&e, 900.0), 1.0);
        assert!(c.value_at(&e, 60.0) > 0.95);
    }

    /// Samples every 3.57 ms of a known curve, with a little noise from a fixed sequence.
    fn synthetic(c: &Curve, noise: f64) -> Vec<(f64, f64)> {
        let e = Easing::new(c.bezier);
        (0..120)
            .map(|i| {
                let t = i as f64 * 3.57;
                let wobble = ((i * 7919 % 13) as f64 / 13.0 - 0.5) * 2.0 * noise;
                (t, c.value_at(&e, t) + wobble)
            })
            .collect()
    }

    #[test]
    fn a_decelerating_scale_is_recovered() {
        let truth = Curve {
            from: 0.89,
            to: 1.0,
            delay_ms: 12.0,
            duration_ms: 210.0,
            bezier: [0.0, 0.0, 0.0, 1.0],
        };
        let fit = fit_curve(
            &synthetic(&truth, 0.0005),
            Fixed {
                to: Some(1.0),
                ..Fixed::default()
            },
        )
        .expect("fit");
        assert!(fit.rms < 0.002, "rms {}", fit.rms);
        assert!((fit.curve.from - 0.89).abs() < 0.005, "{:?}", fit.curve);
        assert!(
            (fit.curve.duration_ms - 210.0).abs() < 25.0,
            "{:?}",
            fit.curve
        );
        assert!((fit.curve.delay_ms - 12.0).abs() < 10.0, "{:?}", fit.curve);
    }

    #[test]
    fn a_linear_fade_with_both_ends_pinned_is_recovered() {
        let truth = Curve {
            from: 0.0,
            to: 1.0,
            delay_ms: 8.0,
            duration_ms: 85.0,
            bezier: [1.0 / 3.0, 1.0 / 3.0, 2.0 / 3.0, 2.0 / 3.0],
        };
        let fit = fit_curve(
            &synthetic(&truth, 0.004),
            Fixed {
                from: Some(0.0),
                to: Some(1.0),
                ..Fixed::default()
            },
        )
        .expect("fit");
        assert!(fit.rms < 0.01, "rms {}", fit.rms);
        assert!(
            (fit.curve.delay_ms - 8.0).abs() < 5.0 && (fit.curve.duration_ms - 85.0).abs() < 10.0,
            "{:?}",
            fit.curve
        );
        // Linear: the half-way value is half way through.
        let e = Easing::new(fit.curve.bezier);
        let mid = fit.curve.delay_ms + fit.curve.duration_ms / 2.0;
        assert!((fit.curve.value_at(&e, mid) - 0.5).abs() < 0.05);
    }

    #[test]
    fn an_accelerating_exit_with_pinned_start_and_duration_is_recovered() {
        let truth = Curve {
            from: 1.0,
            to: 0.945,
            delay_ms: 0.0,
            duration_ms: 150.0,
            bezier: [1.0, 0.0, 1.0, 1.0],
        };
        let fixed = Fixed {
            from: Some(1.0),
            delay: Some(0.0),
            duration: Some(150.0),
            ..Fixed::default()
        };
        let fit = fit_curve(&synthetic(&truth, 0.0003), fixed).expect("fit");
        assert!(fit.rms < 0.001, "rms {}", fit.rms);
        assert!((fit.curve.to - 0.945).abs() < 0.004, "{:?}", fit.curve);
    }

    #[test]
    fn too_few_samples_do_not_fit() {
        assert!(fit_curve(&[(0.0, 0.0), (1.0, 1.0)], Fixed::default()).is_none());
    }

    #[test]
    fn crossings_are_interpolated_and_missing_ones_reported() {
        let rising = [(0.0, 0.0), (10.0, 0.2), (20.0, 0.6), (30.0, 1.0)];
        assert!((crossing_ms(&rising, 0.4).unwrap() - 15.0).abs() < 1e-9);
        let falling = [(0.0, 1.0), (10.0, 0.5), (20.0, 0.0)];
        assert!((crossing_ms(&falling, 0.75).unwrap() - 5.0).abs() < 1e-9);
        assert!(crossing_ms(&rising, 2.0).is_none());
    }

    #[test]
    fn the_progress_table_follows_the_fitted_axis() {
        let c = Curve {
            from: 0.0,
            to: 1.0,
            delay_ms: 0.0,
            duration_ms: 100.0,
            bezier: [0.33, 0.33, 0.67, 0.67],
        };
        let samples: Vec<(f64, f64)> = (0..100).map(|t| (t as f64, t as f64 / 100.0)).collect();
        let table = progress_table(&samples, &c, 4);
        assert_eq!(table.len(), 4);
        for (i, v) in table.iter().enumerate() {
            let want = (i as f64 + 0.5) / 4.0;
            assert!((v.unwrap() - want).abs() < 0.06, "{i}: {v:?}");
        }
    }

    #[test]
    fn spread_of_values() {
        let s = Spread::of(&[2.0, 4.0, 6.0]).unwrap();
        assert_eq!((s.n, s.mean, s.min, s.max), (3, 4.0, 2.0, 6.0));
        assert!((s.sd - (8.0f64 / 3.0).sqrt()).abs() < 1e-12);
        assert!(Spread::of(&[]).is_none());
    }
}

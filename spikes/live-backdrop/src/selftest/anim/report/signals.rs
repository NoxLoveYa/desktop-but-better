//! The signals of one run (opacity, scale, edge positions of the window and of its thumbnail) read from its measured boxes.

use super::*;

pub(super) fn is_entering(event: Event) -> bool {
    matches!(event, Event::Open | Event::Reshow | Event::Restore)
}

pub(super) fn is_morph(event: Event) -> bool {
    matches!(event, Event::Maximize | Event::RestoreDown)
}

/// Opacity below which the edges of a faded window are not trusted (the window is hardly there).
pub(super) const EDGE_TRUST: f32 = 0.12;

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

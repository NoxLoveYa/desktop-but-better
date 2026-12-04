//! Pure rectangle and statistics helpers (no OS calls), unit-tested.

use std::fmt;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect {
    pub l: i32,
    pub t: i32,
    pub r: i32,
    pub b: i32,
}

impl Rect {
    pub fn new(l: i32, t: i32, r: i32, b: i32) -> Self {
        Self { l, t, r, b }
    }
    pub fn w(&self) -> i32 {
        self.r - self.l
    }
    pub fn h(&self) -> i32 {
        self.b - self.t
    }
}

impl fmt::Display for Rect {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "({}, {}, {}, {}) {}x{}", self.l, self.t, self.r, self.b, self.w(), self.h())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    Top,
    Bottom,
}

/// The strip a bar of `size` px asks for after `ABM_QUERYPOS` returned `queried` for its edge: the queried rect cut to
/// `size` on the side of the edge (the sample in the app-bar docs does the same).
pub fn strip(queried: Rect, edge: Edge, size: i32) -> Rect {
    match edge {
        Edge::Top => Rect { b: queried.t + size, ..queried },
        Edge::Bottom => Rect { t: queried.b - size, ..queried },
    }
}

/// Work area expected when `strips` are reserved on a monitor whose work area was `base`: every strip cuts its side.
pub fn expected_work(base: Rect, strips: &[(Edge, Rect)]) -> Rect {
    let mut w = base;
    for (edge, s) in strips {
        match edge {
            Edge::Top => w.t = w.t.max(s.b),
            Edge::Bottom => w.b = w.b.min(s.t),
        }
    }
    w
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stat {
    pub min: f64,
    pub med: f64,
    pub max: f64,
}

/// Min, median, max of `v`; `None` when empty.
pub fn stat(v: &[f64]) -> Option<Stat> {
    if v.is_empty() {
        return None;
    }
    let mut s = v.to_vec();
    s.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let n = s.len();
    let med = if n % 2 == 1 { s[n / 2] } else { (s[n / 2 - 1] + s[n / 2]) / 2.0 };
    Some(Stat { min: s[0], med, max: s[n - 1] })
}

impl fmt::Display for Stat {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "min {:.1} / med {:.1} / max {:.1} ms", self.min, self.med, self.max)
    }
}

/// A recorded change: time (ms since the sampler started) and the values of every watched column.
pub type State = (f64, Vec<Rect>);

/// Time of the first and the last change at or after `origin_ms` in the columns `cols`, relative to `origin_ms`.
/// `states[0]` is the initial reading (not a change). `None` when the columns never changed after `origin_ms`.
pub fn change_span(states: &[State], cols: &[usize], origin_ms: f64) -> Option<(f64, f64)> {
    let mut first = None;
    let mut last = None;
    for pair in states.windows(2) {
        let (prev, cur) = (&pair[0], &pair[1]);
        if cur.0 < origin_ms {
            continue;
        }
        if cols.iter().any(|&c| prev.1.get(c) != cur.1.get(c)) {
            let t = cur.0 - origin_ms;
            first.get_or_insert(t);
            last = Some(t);
        }
    }
    first.zip(last)
}

/// How many times column `col` changed at or after `origin_ms` (1 = one clean step, more = visible intermediate sizes).
pub fn transitions(states: &[State], col: usize, origin_ms: f64) -> usize {
    states
        .windows(2)
        .filter(|p| p[1].0 >= origin_ms && p[0].1.get(col) != p[1].1.get(col))
        .count()
}

#[cfg(test)]
mod tests {
    use super::*;

    const MON: Rect = Rect { l: 0, t: 0, r: 2560, b: 1440 };

    #[test]
    fn strip_cuts_the_edge_side() {
        assert_eq!(strip(MON, Edge::Top, 37), Rect::new(0, 0, 2560, 37));
        assert_eq!(strip(MON, Edge::Bottom, 85), Rect::new(0, 1355, 2560, 1440));
        // QUERYPOS already moved the edge above a taskbar.
        let q = Rect::new(0, 0, 2560, 1392);
        assert_eq!(strip(q, Edge::Bottom, 85), Rect::new(0, 1307, 2560, 1392));
    }

    #[test]
    fn expected_work_applies_every_strip() {
        let base = Rect::new(0, 0, 2560, 1392);
        let top = (Edge::Top, Rect::new(0, 0, 2560, 37));
        let bot = (Edge::Bottom, Rect::new(0, 1307, 2560, 1392));
        assert_eq!(expected_work(base, &[top, bot]), Rect::new(0, 37, 2560, 1307));
        assert_eq!(expected_work(base, &[]), base);
        // A strip outside the work area (under the taskbar) does not shrink it.
        let under = (Edge::Bottom, Rect::new(0, 1400, 2560, 1440));
        assert_eq!(expected_work(base, &[under]), base);
    }

    #[test]
    fn stat_min_median_max() {
        assert_eq!(stat(&[]), None);
        assert_eq!(stat(&[3.0, 1.0, 2.0]), Some(Stat { min: 1.0, med: 2.0, max: 3.0 }));
        assert_eq!(stat(&[4.0, 1.0, 2.0, 3.0]), Some(Stat { min: 1.0, med: 2.5, max: 4.0 }));
    }

    fn st(t: f64, a: i32, b: i32) -> State {
        (t, vec![Rect::new(0, 0, 1, a), Rect::new(0, 0, 1, b)])
    }

    #[test]
    fn change_span_ignores_changes_before_origin() {
        let s = vec![st(0.0, 1, 1), st(5.0, 2, 1), st(40.0, 3, 1), st(55.0, 3, 2), st(70.0, 4, 2)];
        // origin at 30: column 0 changed at 40 and 70, column 1 at 55.
        assert_eq!(change_span(&s, &[0], 30.0), Some((10.0, 40.0)));
        assert_eq!(change_span(&s, &[1], 30.0), Some((25.0, 25.0)));
        assert_eq!(change_span(&s, &[0, 1], 30.0), Some((10.0, 40.0)));
        assert_eq!(change_span(&s, &[1], 60.0), None);
        assert_eq!(change_span(&s[..1], &[0], 0.0), None);
    }

    #[test]
    fn transitions_count_steps() {
        let s = vec![st(0.0, 1, 1), st(5.0, 2, 1), st(40.0, 3, 1), st(55.0, 3, 2)];
        assert_eq!(transitions(&s, 0, 0.0), 2);
        assert_eq!(transitions(&s, 0, 10.0), 1);
        assert_eq!(transitions(&s, 1, 0.0), 1);
    }
}

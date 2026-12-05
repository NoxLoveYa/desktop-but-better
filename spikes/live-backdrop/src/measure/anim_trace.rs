//! LB2b-2: from the raw screen lines of one compositor frame to "where is the test window and how
//! opaque is it". Pure: no Windows calls, so the arithmetic is unit-tested against synthetic frames.
//!
//! **Why lines and not a whole frame.** The frame watcher sees every compositor frame (280 per
//! second); copying and scanning a 2560x1440 frame per frame is far too slow in a debug build, so it
//! reads a few one-pixel rows and columns ([`ProbePlan`]) and keeps their bytes. Rows give the left
//! and right edge of a box, columns the top and bottom; the analysis runs after the run.
//!
//! **What the test window looks like.** The client area of every test window is one flat colour
//! (the *look*, `WINDOW_COLOUR`) over a flat white stage. A pixel of the window at opacity `a` over
//! white is `255 - a (255 - colour)`; the *chroma* of a pixel, `((r - g) + (r - b)) / 2`, is 0 for
//! white and for the grey of a shadow, the grey of a title bar and a translucent taskbar, and
//! `a x chroma(colour)` for the window. So `q = chroma / chroma(colour)` is the opacity of the
//! window at that pixel and nothing else: the shadow DWM draws around the window does not count as
//! part of its box. An edge is where `q` crosses half of the window's own level, interpolated
//! between the two pixel centres around it, so a window scaled by DWM (soft, sub-pixel edges) is
//! measured to a fraction of a pixel.

/// The flat colour of the client area of the test windows (the palette's first entry). Red, so its
/// chroma (204) is large and nothing else on a desktop of greys has any.
pub const WINDOW_COLOUR: [u8; 3] = [204, 0, 0];

/// Below this opacity a strip is taken to hold no window (the shadow and the rounding of 8-bit
/// values are far below it; a faded window under it has no detectable edge either).
pub const MIN_OPACITY: f32 = 0.04;

/// One row (`at` is its y, `from..to` its x) or one column (`at` is its x, `from..to` its y) of
/// the monitor, in monitor-local pixels. `group` tells which object it watches (the window, its
/// thumbnail).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Strip {
    pub group: u8,
    pub at: i32,
    pub from: i32,
    pub to: i32,
}

impl Strip {
    pub fn len(&self) -> usize {
        (self.to - self.from).max(0) as usize
    }
}

/// Which lines to read in every frame.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProbePlan {
    pub rows: Vec<Strip>,
    pub cols: Vec<Strip>,
}

impl ProbePlan {
    /// Rows `every` px apart from `y0` to `y1` (exclusive), each spanning `x0..x1`, and columns
    /// `every` px apart from `x0` to `x1`, each spanning `y0..y1`, for `group`.
    pub fn grid(&mut self, group: u8, (x0, y0, x1, y1): (i32, i32, i32, i32), every: i32) {
        let every = every.max(1);
        let mut y = y0 + every / 2;
        while y < y1 {
            self.rows.push(Strip {
                group,
                at: y,
                from: x0,
                to: x1,
            });
            y += every;
        }
        let mut x = x0 + every / 2;
        while x < x1 {
            self.cols.push(Strip {
                group,
                at: x,
                from: y0,
                to: y1,
            });
            x += every;
        }
    }

    /// Where every strip's pixels are in the raw buffer of one frame.
    pub fn layout(&self) -> Layout {
        let mut row_offset = Vec::with_capacity(self.rows.len());
        let mut rows_px = 0;
        for r in &self.rows {
            row_offset.push(rows_px);
            rows_px += r.len();
        }
        // Columns of the same extent share a block (`from..to`): one block is `to - from` rows of
        // `col_stride` pixels, a column is one slot across it. The reader copies the columns of a
        // block into the matching rectangle of one staging texture, so a column is a vertical slice.
        let mut blocks: Vec<(i32, i32, usize, usize)> = Vec::new(); // (from, to, first row of the block, columns so far)
        let mut col_slot = Vec::with_capacity(self.cols.len());
        let mut col_rows = 0;
        for c in &self.cols {
            let b = match blocks.iter().position(|b| (b.0, b.1) == (c.from, c.to)) {
                Some(b) => b,
                None => {
                    blocks.push((c.from, c.to, col_rows, 0));
                    col_rows += c.len();
                    blocks.len() - 1
                }
            };
            col_slot.push((blocks[b].2, blocks[b].3));
            blocks[b].3 += 1;
        }
        let col_stride = blocks.iter().map(|b| b.3).max().unwrap_or(0);
        Layout {
            row_offset,
            rows_px,
            col_slot,
            col_stride,
            col_rows,
        }
    }

    /// Bytes of the raw buffer of one frame: the rows, then the columns, BGRA.
    #[cfg(test)]
    pub fn raw_len(&self) -> usize {
        let l = self.layout();
        (l.rows_px + l.col_rows * l.col_stride) * 4
    }
}

/// Where the strips of a [`ProbePlan`] are in a frame's raw buffer: row `i` starts at pixel
/// `row_offset[i]`; the columns follow the `rows_px` pixels of the rows, pixel `k` of column `j` at
/// `(rows_px + (slot_row[j] + k) * col_stride + slot_col[j]) * 4`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Layout {
    pub row_offset: Vec<usize>,
    pub rows_px: usize,
    /// `(first row of the column's block, column slot in it)` per column.
    pub col_slot: Vec<(usize, usize)>,
    pub col_stride: usize,
    /// Rows of all column blocks together.
    pub col_rows: usize,
}

/// The raw lines of one frame, as the reader packs them (see [`ProbePlan::layout`]).
pub struct RawLines<'a> {
    plan: &'a ProbePlan,
    data: &'a [u8],
    layout: Layout,
}

impl<'a> RawLines<'a> {
    pub fn new(plan: &'a ProbePlan, data: &'a [u8]) -> Self {
        Self {
            plan,
            data,
            layout: plan.layout(),
        }
    }

    fn row_pixel(&self, row: usize, k: usize) -> [u8; 3] {
        let i = (self.layout.row_offset[row] + k) * 4;
        [self.data[i + 2], self.data[i + 1], self.data[i]]
    }

    fn col_pixel(&self, col: usize, k: usize) -> [u8; 3] {
        let (y0, x) = self.layout.col_slot[col];
        let i = (self.layout.rows_px + (y0 + k) * self.layout.col_stride + x) * 4;
        [self.data[i + 2], self.data[i + 1], self.data[i]]
    }
}

/// The opacity the window would have at a pixel: its chroma against the window colour's.
pub fn opacity_of(px: [u8; 3]) -> f32 {
    let chroma = |p: [u8; 3]| (f32::from(p[0]) * 2.0 - f32::from(p[1]) - f32::from(p[2])) / 2.0;
    (chroma(px) / chroma(WINDOW_COLOUR)).clamp(0.0, 1.5)
}

/// Where a run of window pixels starts and ends along a strip.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Run {
    /// Edge positions in strip coordinates (pixel `i` spans `i..i + 1`).
    pub start: f32,
    pub end: f32,
    /// The window's own level along the run (its opacity).
    pub level: f32,
    /// The run reaches the end of the strip: that edge is the strip's, not the window's.
    pub clipped_start: bool,
    pub clipped_end: bool,
}

fn median(values: &mut [f32]) -> f32 {
    values.sort_by(f32::total_cmp);
    values[values.len() / 2]
}

/// The run of window pixels in a signal of opacities, `None` when there is none (nothing above
/// [`MIN_OPACITY`], or a run narrower than 4 px).
pub fn find_run(q: &[f32]) -> Option<Run> {
    let max = q.iter().copied().fold(0.0f32, f32::max);
    if max < MIN_OPACITY {
        return None;
    }
    // A first guess of the level, then the level of the middle of the run.
    let rough = max * 0.5;
    let first = q.iter().position(|&v| v >= rough)?;
    let last = q.iter().rposition(|&v| v >= rough)?;
    if last < first + 3 {
        return None;
    }
    let span = last - first;
    let level = if span >= 8 {
        median(&mut q[first + span / 4..=last - span / 4].to_vec())
    } else {
        max
    };
    if level < MIN_OPACITY {
        return None;
    }
    let half = level * 0.5;
    let i0 = q.iter().position(|&v| v >= half)?;
    let i1 = q.iter().rposition(|&v| v >= half)?;
    let clipped_start = i0 == 0;
    let clipped_end = i1 + 1 == q.len();
    // Pixel centres are at i + 0.5; the edge is where the level crosses its half between two of them.
    let start = if clipped_start {
        0.0
    } else {
        let (a, b) = (q[i0 - 1], q[i0]);
        (i0 - 1) as f32 + 0.5 + (half - a) / (b - a).max(1e-6)
    };
    let end = if clipped_end {
        q.len() as f32
    } else {
        let (a, b) = (q[i1], q[i1 + 1]);
        i1 as f32 + 0.5 + (a - half) / (a - b).max(1e-6)
    };
    Some(Run {
        start,
        end,
        level,
        clipped_start,
        clipped_end,
    })
}

/// Where the window of one group is in one frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BoxMeasure {
    /// Edges of the client area in monitor-local pixels, sub-pixel.
    pub left: f32,
    pub right: f32,
    pub top: f32,
    pub bottom: f32,
    /// Opacity of the window (0..1), the median over the strips that cross it.
    pub opacity: f32,
    /// Strips that crossed the window (rows, columns): a measure rests on at least 2 of each.
    pub rows: usize,
    pub cols: usize,
    /// Which edges are the end of the strips and not the window's own (left, right, top, bottom):
    /// a window half out of the watched area (flying into the taskbar) has a clipped edge, whose
    /// value is the strip's end.
    pub clipped: [bool; 4],
}

impl BoxMeasure {
    pub fn width(&self) -> f32 {
        self.right - self.left
    }

    pub fn height(&self) -> f32 {
        self.bottom - self.top
    }

    pub fn centre(&self) -> (f32, f32) {
        (
            (self.left + self.right) / 2.0,
            (self.top + self.bottom) / 2.0,
        )
    }

    /// The same box in screen pixels, given the top-left corner of the monitor it was measured on (which is
    /// negative for a monitor left of or above the primary one).
    pub fn to_screen(self, origin: (i32, i32)) -> BoxMeasure {
        let (dx, dy) = (origin.0 as f32, origin.1 as f32);
        BoxMeasure {
            left: self.left + dx,
            right: self.right + dx,
            top: self.top + dy,
            bottom: self.bottom + dy,
            ..self
        }
    }
}

/// One strip's run of window pixels, positioned on the screen.
struct Found {
    start: f32,
    end: f32,
    level: f32,
    clipped_start: bool,
    clipped_end: bool,
}

impl Found {
    fn len(&self) -> f32 {
        self.end - self.start
    }
}

/// The strips (of `group`, rows or columns) that cross the window, with the run each found.
fn runs_of(raw: &RawLines, group: u8, rows: bool) -> Vec<Found> {
    let strips = if rows { &raw.plan.rows } else { &raw.plan.cols };
    let mut q = Vec::new();
    let mut out = Vec::new();
    for (i, strip) in strips.iter().enumerate().filter(|(_, s)| s.group == group) {
        q.clear();
        q.extend((0..strip.len()).map(|k| {
            if rows {
                opacity_of(raw.row_pixel(i, k))
            } else {
                opacity_of(raw.col_pixel(i, k))
            }
        }));
        if let Some(run) = find_run(&q) {
            out.push(Found {
                start: strip.from as f32 + run.start,
                end: strip.from as f32 + run.end,
                level: run.level,
                clipped_start: run.clipped_start,
                clipped_end: run.clipped_end,
            });
        }
    }
    out
}

/// Strips shorter than this fraction of the longest one cross the window near a corner or an edge
/// (rounded corners, a strip that grazes the side): left out of the edge positions.
const FULL_STRIP: f32 = 0.85;

/// The box and opacity of the window of `group` in `raw`, `None` when fewer than two rows and two
/// columns cross it. The edges are the median over the strips that cross the window over (nearly)
/// its whole length.
pub fn measure_group(raw: &RawLines, group: u8) -> Option<BoxMeasure> {
    let rows = runs_of(raw, group, true);
    let cols = runs_of(raw, group, false);
    if rows.len() < 2 || cols.len() < 2 {
        return None;
    }
    let full = |v: &[Found]| -> Vec<usize> {
        let longest = v.iter().map(Found::len).fold(0.0, f32::max);
        (0..v.len())
            .filter(|&i| v[i].len() >= FULL_STRIP * longest)
            .collect()
    };
    let (full_rows, full_cols) = (full(&rows), full(&cols));
    let pick = |v: &[Found], keep: &[usize], value: &dyn Fn(&Found) -> f32| -> f32 {
        let mut values: Vec<f32> = keep.iter().map(|&i| value(&v[i])).collect();
        median(&mut values)
    };
    // An edge is clipped when half of the strips that found it ran into the end of the strip.
    let is_clipped = |v: &[Found], keep: &[usize], end: bool| {
        keep.iter()
            .filter(|&&i| {
                if end {
                    v[i].clipped_end
                } else {
                    v[i].clipped_start
                }
            })
            .count()
            * 2
            >= keep.len()
    };
    let mut levels: Vec<f32> = rows.iter().chain(&cols).map(|f| f.level).collect();
    Some(BoxMeasure {
        left: pick(&rows, &full_rows, &|f| f.start),
        right: pick(&rows, &full_rows, &|f| f.end),
        top: pick(&cols, &full_cols, &|f| f.start),
        bottom: pick(&cols, &full_cols, &|f| f.end),
        opacity: median(&mut levels),
        rows: rows.len(),
        cols: cols.len(),
        clipped: [
            is_clipped(&rows, &full_rows, false),
            is_clipped(&rows, &full_rows, true),
            is_clipped(&cols, &full_cols, false),
            is_clipped(&cols, &full_cols, true),
        ],
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A synthetic screen: white, the grey of a shadow around a window, and a window of
    /// `WINDOW_COLOUR` at `opacity` covering `[l, r) x [t, b)` (edges in fractions of a pixel, area
    /// coverage at the edge pixels).
    fn screen(l: f32, r: f32, t: f32, b: f32, opacity: f32, x: i32, y: i32) -> [u8; 3] {
        let cover =
            |lo: f32, hi: f32, p: i32| (hi.min(p as f32 + 1.0) - lo.max(p as f32)).clamp(0.0, 1.0);
        let c = cover(l, r, x) * cover(t, b, y) * opacity;
        // A 30-px-wide grey shadow (down to 200) outside the window rectangle.
        let near = (x as f32) > l - 30.0
            && (x as f32) < r + 30.0
            && (y as f32) > t - 30.0
            && (y as f32) < b + 30.0;
        let base = if near { 225.0 } else { 255.0 };
        let mut px = [0u8; 3];
        for (k, v) in px.iter_mut().enumerate() {
            *v = (base * (1.0 - c) + f32::from(WINDOW_COLOUR[k]) * c).round() as u8;
        }
        px
    }

    fn raw_of(plan: &ProbePlan, pixel: impl Fn(i32, i32) -> [u8; 3]) -> Vec<u8> {
        let layout = plan.layout();
        let mut data = vec![0u8; plan.raw_len()];
        let put = |data: &mut Vec<u8>, at: usize, p: [u8; 3]| {
            data[at..at + 4].copy_from_slice(&[p[2], p[1], p[0], 255])
        };
        for (i, s) in plan.rows.iter().enumerate() {
            for k in 0..s.len() {
                put(
                    &mut data,
                    (layout.row_offset[i] + k) * 4,
                    pixel(s.from + k as i32, s.at),
                );
            }
        }
        for (j, s) in plan.cols.iter().enumerate() {
            let (y0, x) = layout.col_slot[j];
            for k in 0..s.len() {
                put(
                    &mut data,
                    (layout.rows_px + (y0 + k) * layout.col_stride + x) * 4,
                    pixel(s.at, s.from + k as i32),
                );
            }
        }
        data
    }

    fn plan() -> ProbePlan {
        let mut p = ProbePlan::default();
        p.grid(0, (0, 0, 400, 300), 20);
        p
    }

    #[test]
    fn the_opacity_of_a_pixel_ignores_grey() {
        assert_eq!(opacity_of([255, 255, 255]), 0.0);
        assert_eq!(opacity_of([200, 200, 200]), 0.0);
        assert_eq!(opacity_of([204, 0, 0]), 1.0);
        // Half opaque over white: (255 - 25.5, 127.5, 127.5).
        assert!((opacity_of([230, 128, 128]) - 0.5).abs() < 0.01);
    }

    #[test]
    fn a_sharp_window_is_measured_to_the_pixel() {
        let plan = plan();
        let data = raw_of(&plan, |x, y| screen(100.0, 300.0, 60.0, 220.0, 1.0, x, y));
        let m = measure_group(&RawLines::new(&plan, &data), 0).expect("a box");
        assert!(
            (m.left - 100.0).abs() < 0.05 && (m.right - 300.0).abs() < 0.05,
            "{m:?}"
        );
        assert!(
            (m.top - 60.0).abs() < 0.05 && (m.bottom - 220.0).abs() < 0.05,
            "{m:?}"
        );
        assert!((m.opacity - 1.0).abs() < 0.01, "{m:?}");
        assert!(m.rows >= 6 && m.cols >= 8, "{m:?}");
    }

    #[test]
    fn soft_sub_pixel_edges_and_partial_opacity_are_measured() {
        let plan = plan();
        for (l, r, t, b, a) in [
            (101.3, 299.6, 60.4, 219.2, 0.5),
            (96.78, 304.21, 55.5, 224.9, 0.25),
            (120.0, 281.5, 70.0, 210.5, 0.9),
        ] {
            let data = raw_of(&plan, |x, y| screen(l, r, t, b, a, x, y));
            let m = measure_group(&RawLines::new(&plan, &data), 0).expect("a box");
            let tolerance = 0.1;
            assert!((m.left - l).abs() < tolerance, "left {m:?} for {l}");
            assert!((m.right - r).abs() < tolerance, "right {m:?} for {r}");
            assert!((m.top - t).abs() < tolerance, "top {m:?} for {t}");
            assert!((m.bottom - b).abs() < tolerance, "bottom {m:?} for {b}");
            assert!((m.opacity - a).abs() < 0.02, "opacity {m:?} for {a}");
        }
    }

    #[test]
    fn nothing_is_measured_without_a_window_or_below_the_opacity_floor() {
        let plan = plan();
        let empty = raw_of(&plan, |_, _| [255, 255, 255]);
        assert!(measure_group(&RawLines::new(&plan, &empty), 0).is_none());
        // A shadow alone (grey) is no window.
        let shadow = raw_of(&plan, |_, _| [190, 190, 190]);
        assert!(measure_group(&RawLines::new(&plan, &shadow), 0).is_none());
        let faint = raw_of(&plan, |x, y| screen(100.0, 300.0, 60.0, 220.0, 0.02, x, y));
        assert!(measure_group(&RawLines::new(&plan, &faint), 0).is_none());
        // Another group's strips are not read.
        let some = raw_of(&plan, |x, y| screen(100.0, 300.0, 60.0, 220.0, 1.0, x, y));
        assert!(measure_group(&RawLines::new(&plan, &some), 1).is_none());
    }

    #[test]
    fn a_window_running_out_of_the_watched_area_has_a_clipped_edge() {
        let plan = plan();
        // The window's bottom (400) is below the 300 rows watched.
        let data = raw_of(&plan, |x, y| screen(100.0, 300.0, 60.0, 400.0, 1.0, x, y));
        let m = measure_group(&RawLines::new(&plan, &data), 0).expect("a box");
        assert_eq!(m.clipped, [false, false, false, true], "{m:?}");
        assert!((m.top - 60.0).abs() < 0.05 && m.bottom == 300.0, "{m:?}");
        let inside = raw_of(&plan, |x, y| screen(100.0, 300.0, 60.0, 220.0, 1.0, x, y));
        let m = measure_group(&RawLines::new(&plan, &inside), 0).expect("a box");
        assert_eq!(m.clipped, [false; 4]);
    }

    #[test]
    fn a_run_that_reaches_the_strip_end_is_marked_clipped() {
        let run = find_run(&[0.0, 0.0, 1.0, 1.0, 1.0, 1.0, 1.0]).expect("run");
        assert!(!run.clipped_start && run.clipped_end);
        assert_eq!((run.start, run.end), (2.0, 7.0));
        assert!(
            find_run(&[0.0, 1.0, 1.0, 0.0]).is_none(),
            "narrower than 4 px"
        );
    }

    #[test]
    fn a_wide_edge_still_crosses_at_half() {
        // A two-pixel ramp: 0, 0.25, 0.75, 1 ... centres at 1.5 and 2.5 give the half-level crossing at 2.0.
        let mut q = vec![0.0, 0.25, 0.75];
        q.extend([1.0; 10]);
        q.extend([0.75, 0.25, 0.0]);
        let run = find_run(&q).expect("run");
        assert!((run.start - 2.0).abs() < 1e-4, "{run:?}");
        assert!((run.end - (q.len() as f32 - 2.0)).abs() < 1e-4, "{run:?}");
    }

    #[test]
    fn the_plan_grid_covers_the_rectangle_and_sizes_the_buffer() {
        let mut p = ProbePlan::default();
        p.grid(1, (10, 20, 110, 80), 20);
        assert_eq!(p.rows.len(), 3);
        assert_eq!(p.cols.len(), 5);
        assert_eq!((p.rows[0].at, p.rows[0].from, p.rows[0].to), (30, 10, 110));
        assert_eq!((p.cols[0].at, p.cols[0].from, p.cols[0].to), (20, 20, 80));
        let l = p.layout();
        assert_eq!(l.row_offset, vec![0, 100, 200]);
        assert_eq!((l.rows_px, l.col_stride, l.col_rows), (300, 5, 60));
        assert_eq!(p.raw_len(), (300 + 5 * 60) * 4);
    }

    #[test]
    fn strips_of_different_extents_share_the_buffer_without_waste() {
        // A coarse grid over a big area and a fine one over a small area: rows and column blocks
        // are packed by their own lengths.
        let mut p = ProbePlan::default();
        p.grid(0, (0, 0, 400, 300), 100);
        p.grid(0, (100, 100, 140, 130), 10);
        let l = p.layout();
        assert_eq!(p.rows.len(), 3 + 3);
        assert_eq!(l.rows_px, 3 * 400 + 3 * 40);
        // Two blocks: 4 coarse columns of 300 rows, 4 fine columns of 30 rows.
        assert_eq!((l.col_rows, l.col_stride), (330, 4));
        assert_eq!(l.col_slot[4], (300, 0));
        assert!(p.raw_len() < (6 * 400 + 8 * 300) * 4);
        // A measure reads the right pixels back from such a buffer.
        let data = raw_of(&p, |x, y| screen(100.0, 140.0, 100.0, 130.0, 1.0, x, y));
        let m = measure_group(&RawLines::new(&p, &data), 0).expect("a box");
        assert!(
            (m.left - 100.0).abs() < 0.1 && (m.right - 140.0).abs() < 0.1,
            "{m:?}"
        );
        assert!(
            (m.top - 100.0).abs() < 0.1 && (m.bottom - 130.0).abs() < 0.1,
            "{m:?}"
        );
    }
}

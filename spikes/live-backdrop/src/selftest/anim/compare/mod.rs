//! LB2b-3: the arithmetic of `--test anim`, pure and unit-tested: the glass's blur applied to a
//! difference, the screen's state at a time, the mirror's frames paired with it, an opacity estimate
//! for the "no pop" rule, and the statistics the report prints.
//!
//! **Pairing.** A mirror frame (the window capture of the mirror) and a screen frame (the monitor
//! capture) of the same compositor frame carry capture times that agree to within one frame period
//! (LB2 measured 0 or one period). The screen delivers a frame only when it changes, so the screen's
//! state at time `t` is its last frame at or before `t` (the baseline before the first one). Each mirror
//! frame is held against the states at `t - P`, `t` and `t + P`; the closest of the three is the
//! *paired* one (the cross-capture ambiguity is not an error of the animator), and the state at `t`
//! alone is the *strict* one; the report prints both.

/// A mirror frame whose blurred difference from the screen at its own time is at most this many levels is
/// paired with that state and the neighbouring ones are not tried (see `compare`).
const CLOSE_ENOUGH_LEVELS: f32 = 3.0;

/// A frame with its capture time (`win::qpc_100ns` units).
pub struct Timed {
    pub time: i64,
    pub bgra: Vec<u8>,
}

/// The glass's blur (`GaussianBlur`, σ in pixels) as normalised taps; the radius is 3σ.
fn kernel(sigma: f32) -> Vec<f32> {
    let radius = (3.0 * sigma).ceil().max(1.0) as i32;
    let mut k: Vec<f32> = (-radius..=radius)
        .map(|i| (-(i * i) as f32 / (2.0 * sigma * sigma)).exp())
        .collect();
    let sum: f32 = k.iter().sum();
    k.iter_mut().for_each(|v| *v /= sum);
    k
}

/// PSNR (dB, over all three channels of the whole image) and the largest absolute difference (levels)
/// of two BGRA images of `w` x `h` after the same Gaussian blur (σ, edges clamped). The blur is linear,
/// so it is applied to the difference, and only where the difference can be non-zero (the box of the
/// differing pixels grown by 3σ): a window and its shadow in a 2580 px wide region cost a few ms
/// instead of a pass over the whole image. Identical images give `(inf, 0)`.
pub fn blurred_diff(a: &[u8], b: &[u8], w: usize, h: usize, sigma: f32) -> (f64, f32) {
    assert_eq!(a.len(), w * h * 4);
    assert_eq!(b.len(), w * h * 4);
    // The box of the pixels that differ (rows by slice comparison first: it is a memcmp).
    let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0usize, 0usize);
    for y in 0..h {
        let row = y * w * 4..(y + 1) * w * 4;
        if a[row.clone()] == b[row.clone()] {
            continue;
        }
        let (ra, rb) = (&a[row.clone()], &b[row]);
        for x in 0..w {
            if ra[x * 4..x * 4 + 3] != rb[x * 4..x * 4 + 3] {
                x0 = x0.min(x);
                x1 = x1.max(x + 1);
                y0 = y0.min(y);
                y1 = y1.max(y + 1);
            }
        }
    }
    if x1 <= x0 || y1 <= y0 {
        return (f64::INFINITY, 0.0);
    }
    let k = kernel(sigma);
    let r = (k.len() / 2) as isize;
    let (bx0, bx1) = (x0.saturating_sub(r as usize), (x1 + r as usize).min(w));
    let (by0, by1) = (y0.saturating_sub(r as usize), (y1 + r as usize).min(h));
    let bw = bx1 - bx0;
    let diff = |x: isize, y: usize, c: usize| -> f32 {
        let x = x.clamp(0, w as isize - 1) as usize;
        let i = (y * w + x) * 4 + c;
        f32::from(a[i]) - f32::from(b[i])
    };
    // Horizontal pass on the rows that can differ, over the grown columns.
    let rows = y1 - y0;
    let mut hb = vec![0.0f32; rows * bw * 3];
    for y in y0..y1 {
        for x in bx0..bx1 {
            for c in 0..3 {
                let mut sum = 0.0;
                for (t, kv) in k.iter().enumerate() {
                    sum += kv * diff(x as isize + t as isize - r, y, c);
                }
                hb[((y - y0) * bw + (x - bx0)) * 3 + c] = sum;
            }
        }
    }
    // Vertical pass over the grown rows; a tap outside the image repeats the edge row.
    let (mut sum_sq, mut max) = (0.0f64, 0.0f32);
    for y in by0..by1 {
        for x in 0..bw {
            for c in 0..3 {
                let mut sum = 0.0;
                for (t, kv) in k.iter().enumerate() {
                    let yy = (y as isize + t as isize - r).clamp(0, h as isize - 1) as usize;
                    if (y0..y1).contains(&yy) {
                        sum += kv * hb[((yy - y0) * bw + x) * 3 + c];
                    }
                }
                sum_sq += f64::from(sum) * f64::from(sum);
                max = max.max(sum.abs());
            }
        }
    }
    if sum_sq == 0.0 {
        return (f64::INFINITY, max);
    }
    let mse = sum_sq / (w * h * 3) as f64;
    (10.0 * (255.0f64 * 255.0 / mse).log10(), max)
}

/// The screen's state at `t`: its last frame at or before `t`, the baseline before the first.
pub fn state_at<'a>(screen: &'a [Timed], baseline: &'a [u8], t: i64) -> &'a [u8] {
    match screen.iter().rposition(|f| f.time <= t) {
        Some(i) => &screen[i].bgra,
        None => baseline,
    }
}

/// How a mirror frame compares with the screen.
#[derive(Clone, Debug, PartialEq)]
pub struct FrameStat {
    /// Index of the mirror frame in the slice that was compared.
    pub index: usize,
    /// The mirror frame's time, ms after the Win32 call.
    pub t_ms: f64,
    /// Which state was the closest: -1, 0 or +1 frame periods.
    pub offset: i32,
    /// The paired state, unblurred: PSNR dB and largest difference.
    pub raw_psnr: f64,
    pub raw_max: u8,
    /// The paired state after the glass's blur.
    pub blur_psnr: f64,
    pub blur_max: f32,
    /// The state at the frame's own time (no tolerance), after the blur.
    pub strict_blur_psnr: f64,
    pub strict_blur_max: f32,
    /// How much more opaque the window is in the mirror than in the screen at the probe pixel (the
    /// largest over the three states), `None` without a probe.
    pub pop: Option<f32>,
}

/// Where and what to measure for the "no pop" rule.
pub struct Probe {
    pub x: usize,
    pub y: usize,
    /// The backdrop image (per pixel): the baseline for a window that opens, the picture after it
    /// left for one that hides or closes.
    pub backdrop: Vec<u8>,
    /// RGB of the window's client area.
    pub window: [u8; 3],
}

/// How much of `window` there is in `px` over `backdrop` (0 backdrop, 1 window), `None` where the two
/// are too alike to tell (under 122 levels apart).
pub fn opacity_estimate(px: [u8; 3], backdrop: [u8; 3], window: [u8; 3]) -> Option<f32> {
    let d: [f32; 3] = std::array::from_fn(|c| f32::from(window[c]) - f32::from(backdrop[c]));
    let dd: f32 = d.iter().map(|v| v * v).sum();
    if dd < 15_000.0 {
        return None;
    }
    let p: f32 = (0..3).map(|c| (f32::from(px[c]) - f32::from(backdrop[c])) * d[c]).sum();
    Some(p / dd)
}

fn rgb_at(img: &[u8], w: usize, x: usize, y: usize) -> [u8; 3] {
    let i = (y * w + x) * 4;
    [img[i + 2], img[i + 1], img[i]]
}

/// The window's opacity at the probe: the median over a 5 x 3 patch (the 8 px bars of the stage behind
/// it have edges), `None` when no pixel of the patch can tell.
pub fn patch_opacity(img: &[u8], w: usize, h: usize, probe: &Probe) -> Option<f32> {
    patch_opacity_shifted(img, w, h, probe, (0, 0))
}

/// [`patch_opacity`] with the patch moved by `shift` pixels.
pub fn patch_opacity_shifted(
    img: &[u8],
    w: usize,
    h: usize,
    probe: &Probe,
    shift: (i32, i32),
) -> Option<f32> {
    let mut values: Vec<f32> = Vec::new();
    for dy in -1i32..=1 {
        for dx in -2i32..=2 {
            let x = (probe.x as i32 + shift.0 + dx).clamp(0, w as i32 - 1) as usize;
            let y = (probe.y as i32 + shift.1 + dy).clamp(0, h as i32 - 1) as usize;
            if let Some(a) = opacity_estimate(
                rgb_at(img, w, x, y),
                rgb_at(&probe.backdrop, w, x, y),
                probe.window,
            ) {
                values.push(a);
            }
        }
    }
    if values.len() < 8 {
        return None;
    }
    values.sort_by(f32::total_cmp);
    Some(values[values.len() / 2])
}

/// How far (pixels, each way) the screen's patch may be moved when the window's opacity in the mirror is
/// held against it: an edge of the window in the probe's patch is a position error, not a pop.
const POP_SHIFT_PX: i32 = 2;

/// The most opaque the window is anywhere within `POP_SHIFT_PX` of the probe in `img`.
fn max_patch_opacity(img: &[u8], w: usize, h: usize, probe: &Probe) -> Option<f32> {
    let mut best: Option<f32> = None;
    for dy in -POP_SHIFT_PX..=POP_SHIFT_PX {
        for dx in -POP_SHIFT_PX..=POP_SHIFT_PX {
            if let Some(a) = patch_opacity_shifted(img, w, h, probe, (dx, dy)) {
                best = Some(best.map_or(a, |b| b.max(a)));
            }
        }
    }
    best
}

/// The pixel the window covers most of the time, over `frames` (the screen's frames of the event):
/// the probe of the "no pop" rule. A coarse grid (8 x 2 px) of candidates, at most 12 frames sampled
/// evenly; the best is the one with the highest mean opacity that is fully covered (>= 0.9) in some
/// frame and has a patch that can tell. `None` when the window never covers anything solidly.
pub fn choose_probe(
    frames: &[Timed],
    backdrop: Vec<u8>,
    w: usize,
    h: usize,
    window: [u8; 3],
) -> Option<Probe> {
    if frames.is_empty() {
        return None;
    }
    let step = frames.len().div_ceil(12);
    let sampled: Vec<&Timed> = frames.iter().step_by(step).chain(frames.last()).collect();
    let mut probe = Probe { x: 0, y: 0, backdrop, window };
    let mut best: Option<(f32, usize, usize)> = None;
    for y in (2..h.saturating_sub(2)).step_by(2) {
        for x in (3..w.saturating_sub(3)).step_by(8) {
            probe.x = x;
            probe.y = y;
            let values: Vec<f32> = sampled
                .iter()
                .map(|f| patch_opacity(&f.bgra, w, h, &probe))
                .collect::<Option<Vec<f32>>>()
                .unwrap_or_default();
            if values.is_empty() || values.iter().all(|&a| a < 0.9) {
                continue;
            }
            let mean = values.iter().sum::<f32>() / values.len() as f32;
            if best.is_none_or(|b| mean > b.0) {
                best = Some((mean, x, y));
            }
        }
    }
    best.map(|(_, x, y)| Probe { x, y, ..probe })
}

/// Milliseconds after `call` at which the screen's change from `baseline` is half of its final size:
/// the mean absolute difference over a sparse grid of pixels (every 4th column, every 2nd row) of each
/// frame against `baseline` rises from nothing to its value in the last frame, and this is where it
/// crosses half of that (interpolated between the two frames around it). It follows the whole window
/// (title bar, frame, shadow, client), so it is the start of the animation as the eye sees it, whatever
/// part is in the region. `None` when the screen did not change or never gets half way.
pub fn half_change_ms(screen: &[Timed], baseline: &[u8], call: i64) -> Option<f64> {
    let grid = |img: &[u8]| -> f64 {
        let px = img.as_chunks::<4>().0;
        let (mut sum, mut n) = (0u64, 0u64);
        for (i, (p, b)) in px.iter().zip(baseline.as_chunks::<4>().0).enumerate() {
            if i % 4 == 0 {
                sum += (0..3).map(|c| u64::from(p[c].abs_diff(b[c]))).sum::<u64>();
                n += 3;
            }
        }
        sum as f64 / n.max(1) as f64
    };
    let series: Vec<(f64, f64)> = screen
        .iter()
        .map(|f| ((f.time - call) as f64 / 10_000.0, grid(&f.bgra)))
        .collect();
    let end = series.last()?.1;
    if end < 0.05 {
        return None;
    }
    series.windows(2).find_map(|p| {
        let ((t0, d0), (t1, d1)) = (p[0], p[1]);
        (d0 < end / 2.0 && d1 >= end / 2.0).then(|| t0 + (t1 - t0) * (end / 2.0 - d0) / (d1 - d0))
    })
}

/// Where `call` falls inside the compositor's frame cycle, in ms (0 to the period): the screen frames'
/// capture times are one compositor frame apart, so `call` modulo the period, counted from the first
/// frame's time, tells how long after a frame boundary the call was made.
pub fn call_phase_ms(screen: &[Timed], call: i64, period: i64) -> Option<f64> {
    let first = screen.first()?;
    Some((call - first.time).rem_euclid(period) as f64 / 10_000.0)
}

/// Pearson correlation and least-squares slope (y per x) of `(x, y)` pairs; `None` under three points or
/// with no spread in x or y.
pub fn correlation(points: &[(f64, f64)]) -> Option<(f64, f64)> {
    if points.len() < 3 {
        return None;
    }
    let n = points.len() as f64;
    let (mx, my) = (
        points.iter().map(|p| p.0).sum::<f64>() / n,
        points.iter().map(|p| p.1).sum::<f64>() / n,
    );
    let sxx: f64 = points.iter().map(|p| (p.0 - mx).powi(2)).sum();
    let syy: f64 = points.iter().map(|p| (p.1 - my).powi(2)).sum();
    let sxy: f64 = points.iter().map(|p| (p.0 - mx) * (p.1 - my)).sum();
    (sxx > 0.0 && syy > 0.0).then(|| (sxy / (sxx * syy).sqrt(), sxy / sxx))
}

/// Holds every mirror frame within `from_ms..=to_ms` after `call` against the screen. `period` is one
/// compositor frame (100 ns); `sigma` the glass's blur in pixels.
#[allow(clippy::too_many_arguments)]
pub fn compare(
    mirror: &[Timed],
    screen: &[Timed],
    baseline: &[u8],
    w: usize,
    h: usize,
    period: i64,
    sigma: f32,
    call: i64,
    from_ms: f64,
    to_ms: f64,
    probe: Option<&Probe>,
) -> Vec<FrameStat> {
    let mut out = Vec::new();
    for (index, m) in mirror.iter().enumerate() {
        let t_ms = (m.time - call) as f64 / 10_000.0;
        if t_ms < from_ms || t_ms > to_ms {
            continue;
        }
        // The three states, and the mirror frame against each.
        let mut best: Option<(i32, f64, f32)> = None;
        let mut strict = (f64::INFINITY, 0.0f32);
        let mut pop: Option<f32> = None;
        let a_mirror = probe.and_then(|p| patch_opacity(&m.bgra, w, h, p));
        for offset in [0i32, -1, 1] {
            // A frame that is already within a few levels of the screen at its own time is as close as
            // the pairing needs to know (a blurred filter over the window's box costs seconds in a debug
            // build): the neighbours are looked at only when it is not.
            if offset != 0 && best.is_some_and(|b| b.2 <= CLOSE_ENOUGH_LEVELS) {
                break;
            }
            let state = state_at(screen, baseline, m.time + i64::from(offset) * period + period / 8);
            let (db, max) = blurred_diff(&m.bgra, state, w, h, sigma);
            if offset == 0 {
                strict = (db, max);
            }
            if best.is_none_or(|b| max < b.2) {
                best = Some((offset, db, max));
            }
            if let (Some(p), Some(am)) = (probe, a_mirror) {
                if let Some(a_screen) = max_patch_opacity(state, w, h, p) {
                    let over = am - a_screen;
                    // The largest of the three states: the screen at its most opaque.
                    pop = Some(pop.map_or(over, |q| q.min(over)));
                }
            }
        }
        let Some((offset, blur_psnr, blur_max)) = best else {
            continue;
        };
        let state = state_at(screen, baseline, m.time + i64::from(offset) * period + period / 8);
        let (raw_psnr, raw_max) = crate::selftest::support::analysis::psnr(&m.bgra, state);
        out.push(FrameStat {
            index,
            t_ms,
            offset,
            raw_psnr,
            raw_max,
            blur_psnr,
            blur_max,
            strict_blur_psnr: strict.0,
            strict_blur_max: strict.1,
            pop,
        });
    }
    out
}

/// The box `(x0, y0, x1, y1)` (inclusive pixels) of the pixels of a BGRA frame that are at least half way
/// from white to the client colour `rgb` along the blue-red axis (the client colour is bluish, the title
/// bar and the shadow are grey), `None` when there is none.
pub fn client_box(bgra: &[u8], w: usize, h: usize, rgb: [u8; 3]) -> Option<(usize, usize, usize, usize)> {
    let axis = i32::from(rgb[2]) - i32::from(rgb[0]);
    let (mut x0, mut y0, mut x1, mut y1) = (usize::MAX, usize::MAX, 0usize, 0usize);
    let mut count = 0usize;
    for y in 0..h {
        for x in 0..w {
            let i = (y * w + x) * 4;
            if i32::from(bgra[i]) - i32::from(bgra[i + 2]) > axis / 2 {
                x0 = x0.min(x);
                y0 = y0.min(y);
                x1 = x1.max(x);
                y1 = y1.max(y);
                count += 1;
            }
        }
    }
    (count > 0).then_some((x0, y0, x1, y1))
}

/// What a screen frame says about a minimise's scale anchor (LB2b-4): the client area of a window that
/// shrinks about a fixed point `P` is a box of the client colour, `s` times its unscaled size, with its
/// centre at `P + s (centre - P)`. Given the frame (`w` x `h` BGRA, its top-left corner at `origin` on the
/// screen), the unscaled client rectangle `client` (`x, y, w, h`) and its colour `rgb`, this finds the box
/// and returns `(s, Px, Py)`. `None` unless the box is whole (it touches no edge of the frame, is at least
/// 16 px wide and has the client's aspect ratio) and the window is small enough for `P` to be well
/// conditioned (`s` between 0.03 and 0.6).
pub fn minimise_anchor(
    bgra: &[u8],
    w: usize,
    h: usize,
    origin: (i32, i32),
    client: (i32, i32, u32, u32),
    rgb: [u8; 3],
) -> Option<(f64, f64, f64)> {
    let (x0, y0, x1, y1) = client_box(bgra, w, h, rgb)?;
    // The sides must be whole; the top may be cut by the frame (a region is a thin strip and the window
    // flies in from above), the bottom edge then says where the box is.
    if x0 == 0 || x1 + 1 >= w || y1 + 1 >= h {
        return None;
    }
    let (bw, bh) = ((x1 + 1 - x0) as f64, (y1 + 1 - y0) as f64);
    let s = bw / f64::from(client.2);
    let aspect = (bh / bw) / (f64::from(client.3) / f64::from(client.2));
    if bw < 16.0 || (y0 > 0 && !(0.92..=1.08).contains(&aspect)) || !(0.03..=0.6).contains(&s) {
        return None;
    }
    let centre_x = f64::from(origin.0) + (x0 + x1 + 1) as f64 / 2.0;
    let bottom = f64::from(origin.1) + (y1 + 1) as f64;
    let c0x = f64::from(client.0) + f64::from(client.2) / 2.0;
    let b0 = f64::from(client.1) + f64::from(client.3);
    Some((s, (centre_x - s * c0x) / (1.0 - s), (bottom - s * b0) / (1.0 - s)))
}

/// Minimum, median and maximum of a series (`None` when empty). Infinite values (identical frames)
/// take part: a median of "inf" is a series of exact frames.
pub fn min_median_max(values: &[f64]) -> Option<(f64, f64, f64)> {
    if values.is_empty() {
        return None;
    }
    let mut v = values.to_vec();
    v.sort_by(f64::total_cmp);
    Some((v[0], v[v.len() / 2], v[v.len() - 1]))
}

/// dB for a table: `inf` for identical.
pub fn db_text(db: f64) -> String {
    if db.is_infinite() {
        "inf".to_string()
    } else {
        format!("{db:.1}")
    }
}

#[cfg(test)]
mod tests;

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
        let (raw_psnr, raw_max) = super::analysis::psnr(&m.bgra, state);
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
mod tests {
    use super::*;

    const W: usize = 64;
    const H: usize = 24;

    fn flat(v: u8) -> Vec<u8> {
        std::iter::repeat_n([v, v, v, 255u8], W * H).flatten().collect()
    }

    fn with_patch(base: &[u8], x0: usize, y0: usize, x1: usize, y1: usize, v: u8) -> Vec<u8> {
        let mut img = base.to_vec();
        for y in y0..y1 {
            for x in x0..x1 {
                img[(y * W + x) * 4..(y * W + x) * 4 + 3].fill(v);
            }
        }
        img
    }

    #[test]
    fn identical_images_are_infinitely_alike_and_the_blur_of_a_flat_step_is_gentler() {
        let a = flat(100);
        assert_eq!(blurred_diff(&a, &a, W, H, 3.0), (f64::INFINITY, 0.0));
        // A 20-level step on a big enough patch: a sharp edge differs by 20, the blurred one by a
        // little less in the middle of the patch and not at all by more than 20.
        let b = with_patch(&a, 10, 4, 50, 20, 120);
        let (_, max) = blurred_diff(&a, &b, W, H, 3.0);
        assert!(max <= 20.0 + 1e-3 && max > 19.0, "{max}");
        // A single pixel is mostly blurred away.
        let c = with_patch(&a, 30, 10, 31, 11, 200);
        let (_, one) = blurred_diff(&a, &c, W, H, 3.0);
        assert!(one < 100.0 * 0.06 + 1.0, "{one}");
    }

    #[test]
    fn blurring_the_difference_equals_the_difference_of_the_blurred_images() {
        // The shortcut is only right if the blur is linear: check it against a plain blur of both.
        fn blur_full(img: &[u8], sigma: f32) -> Vec<f32> {
            let k = kernel(sigma);
            let r = (k.len() / 2) as isize;
            let at = |x: isize, y: isize, c: usize| {
                let (x, y) = (x.clamp(0, W as isize - 1) as usize, y.clamp(0, H as isize - 1) as usize);
                f32::from(img[(y * W + x) * 4 + c])
            };
            let mut tmp = vec![0.0f32; W * H * 3];
            for y in 0..H {
                for x in 0..W {
                    for c in 0..3 {
                        tmp[(y * W + x) * 3 + c] = k
                            .iter()
                            .enumerate()
                            .map(|(t, kv)| kv * at(x as isize + t as isize - r, y as isize, c))
                            .sum();
                    }
                }
            }
            let mut out = vec![0.0f32; W * H * 3];
            for y in 0..H {
                for x in 0..W {
                    for c in 0..3 {
                        out[(y * W + x) * 3 + c] = k
                            .iter()
                            .enumerate()
                            .map(|(t, kv)| {
                                let yy = (y as isize + t as isize - r).clamp(0, H as isize - 1) as usize;
                                kv * tmp[(yy * W + x) * 3 + c]
                            })
                            .sum();
                    }
                }
            }
            out
        }
        // Patches at an edge of the image too: the clamped taps matter there.
        let a = with_patch(&with_patch(&flat(90), 0, 0, 12, 7, 200), 40, 15, 60, 24, 30);
        let b = with_patch(&with_patch(&flat(90), 0, 0, 15, 9, 150), 38, 12, 62, 24, 60);
        let sigma = 2.5;
        let (fa, fb) = (blur_full(&a, sigma), blur_full(&b, sigma));
        let max = fa.iter().zip(&fb).map(|(p, q)| (p - q).abs()).fold(0.0f32, f32::max);
        let sq: f64 = fa.iter().zip(&fb).map(|(p, q)| f64::from(p - q).powi(2)).sum();
        let want_db = 10.0 * (255.0f64 * 255.0 / (sq / (W * H * 3) as f64)).log10();
        let (db, got_max) = blurred_diff(&a, &b, W, H, sigma);
        assert!((got_max - max).abs() < 1e-2, "{got_max} against {max}");
        assert!((db - want_db).abs() < 1e-3, "{db} against {want_db}");
    }

    #[test]
    fn the_anchor_of_a_shrinking_window_is_read_from_its_client_box() {
        // A 480 x 320 client at (640, 300) shrunk to 0.1 about (1390, 1392): a 48 x 32 box whose centre is
        // (1390 + 0.1 (880 - 1390), 1392 + 0.1 (460 - 1392)) = (1339, 1298.8). The frame is 200 x 100 at
        // (1250, 1250): x 65..113, y 33..65 (the box is painted on whole pixels, a quarter off).
        let (fw, fh) = (200usize, 100usize);
        let mut img = vec![255u8; fw * fh * 4];
        for y in 33..65 {
            for x in 65..113 {
                let i = (y * fw + x) * 4;
                img[i..i + 3].copy_from_slice(&[160, 100, 80]); // BGR of (80, 100, 160)
            }
        }
        let (s, px, py) = minimise_anchor(&img, fw, fh, (1250, 1250), (640, 300, 480, 320), [80, 100, 160]).expect("a box");
        assert!((s - 0.1).abs() < 1e-9);
        assert!((px - 1390.0).abs() < 2.0 && (py - 1392.0).abs() < 2.0, "({px}, {py})");
        // The same box with its top cut off by the frame (the frame starts at row 40, in the middle of
        // the box) still gives the anchor, from its bottom edge and its width.
        let cut_top = &img[(40 * fw * 4)..];
        let (s2, px2, py2) =
            minimise_anchor(cut_top, fw, fh - 40, (1250, 1290), (640, 300, 480, 320), [80, 100, 160]).expect("cut top");
        assert!((s2 - 0.1).abs() < 1e-9);
        assert!((px2 - 1390.0).abs() < 2.0 && (py2 - 1392.0).abs() < 2.0, "({px2}, {py2})");
        // A box whose side touches the frame's edge is cut off: nothing is claimed. Neither is a window
        // that has not shrunk yet, and an empty frame.
        let mut cut = img.clone();
        for y in 33..65 {
            for x in 0..65 {
                let i = (y * fw + x) * 4;
                cut[i..i + 3].copy_from_slice(&[160, 100, 80]);
            }
        }
        assert!(minimise_anchor(&cut, fw, fh, (1250, 1250), (640, 300, 480, 320), [80, 100, 160]).is_none());
        assert!(minimise_anchor(&vec![255u8; fw * fh * 4], fw, fh, (0, 0), (640, 300, 480, 320), [80, 100, 160]).is_none());
        assert!(minimise_anchor(&img, fw, fh, (1250, 1250), (640, 300, 4800, 3200), [80, 100, 160]).is_none());
    }

    #[test]
    fn the_screen_state_is_its_last_frame_at_or_before_the_time() {
        let base = flat(10);
        let screen = vec![
            Timed { time: 100, bgra: flat(50) },
            Timed { time: 200, bgra: flat(60) },
        ];
        assert_eq!(state_at(&screen, &base, 50)[0], 10);
        assert_eq!(state_at(&screen, &base, 100)[0], 50);
        assert_eq!(state_at(&screen, &base, 199)[0], 50);
        assert_eq!(state_at(&screen, &base, 900)[0], 60);
        assert_eq!(state_at(&[], &base, 5)[0], 10);
    }

    #[test]
    fn opacity_is_read_back_from_a_blend_over_any_backdrop() {
        let win = [204, 0, 0];
        // Over white, over a dark red-free backdrop and over a bar of the palette.
        for bg in [[255u8, 255, 255], [20, 30, 160], [0, 204, 80]] {
            for a in [0.0f32, 0.25, 0.5, 1.0] {
                let px: [u8; 3] = std::array::from_fn(|c| {
                    (f32::from(bg[c]) + a * (f32::from(win[c]) - f32::from(bg[c]))).round() as u8
                });
                let got = opacity_estimate(px, bg, win).expect("distinct");
                assert!((got - a).abs() < 0.02, "{bg:?} {a}: {got}");
            }
        }
        // A backdrop that is nearly the window's colour cannot tell.
        assert!(opacity_estimate([200, 3, 3], [200, 10, 10], win).is_none());
    }

    #[test]
    fn the_probe_is_a_pixel_the_window_covers_and_pop_is_how_much_more_the_mirror_shows() {
        let backdrop = flat(255);
        let red = [0u8, 0, 204]; // BGR
        let paint = |a: f32| {
            let mut img = backdrop.clone();
            for y in 4..20 {
                for x in 20..50 {
                    let i = (y * W + x) * 4;
                    for c in 0..3 {
                        img[i + c] = (255.0 + a * (f32::from(red[c]) - 255.0)).round() as u8;
                    }
                }
            }
            img
        };
        let screen: Vec<Timed> = [0.2f32, 0.6, 1.0]
            .iter()
            .enumerate()
            .map(|(i, &a)| Timed { time: 1000 * (i as i64 + 1), bgra: paint(a) })
            .collect();
        let probe = choose_probe(&screen, backdrop.clone(), W, H, [204, 0, 0]).expect("a probe");
        assert!((20..50).contains(&probe.x) && (4..20).contains(&probe.y), "{} {}", probe.x, probe.y);
        // The mirror frame at t = 2000 shows the window at 0.6 (right) or at 1.0 (a pop: too much).
        let right = vec![Timed { time: 2000, bgra: paint(0.6) }];
        let too_much = vec![Timed { time: 2000, bgra: paint(1.0) }];
        let go = |mirror: &[Timed]| {
            compare(mirror, &screen, &backdrop, W, H, 500, 2.0, 0, -1e9, 1e9, Some(&probe))
        };
        let exact = go(&right);
        assert_eq!(exact.len(), 1);
        assert!(exact[0].pop.unwrap() <= 0.01, "{:?}", exact[0].pop);
        assert_eq!(exact[0].offset, 0);
        assert_eq!(exact[0].raw_max, 0);
        // 1.0 is what the screen shows from t = 3000, two periods (1000) after the frame: no state
        // within one period has it, so the mirror shows 0.4 more than the screen at its most opaque.
        let popped = go(&too_much);
        assert!(popped[0].pop.unwrap() > 0.15, "{:?}", popped[0].pop);
    }

    #[test]
    fn a_mirror_frame_may_be_a_period_off_and_is_paired_with_the_closest_state() {
        let backdrop = flat(255);
        let screen = vec![
            Timed { time: 1000, bgra: flat(200) },
            Timed { time: 1500, bgra: flat(150) },
            Timed { time: 2000, bgra: flat(100) },
        ];
        // The mirror shows what the screen showed at 1500 but is stamped 2000 (a frame late).
        let mirror = vec![Timed { time: 2000, bgra: flat(150) }];
        let stats = compare(&mirror, &screen, &backdrop, W, H, 500, 2.0, 0, -1e9, 1e9, None);
        assert_eq!(stats.len(), 1);
        let s = &stats[0];
        assert_eq!(s.offset, -1);
        assert_eq!((s.raw_max, s.blur_max), (0, 0.0));
        // Held against its own time (no tolerance) it is 50 levels off.
        assert!((s.strict_blur_max - 50.0).abs() < 1e-3);
        // Frames outside the window of interest are left out.
        let none = compare(&mirror, &screen, &backdrop, W, H, 500, 2.0, 0, -1e9, 0.1, None);
        assert!(none.is_empty());
    }

    #[test]
    fn the_call_phase_and_the_half_opacity_time_are_found_and_correlated() {
        // Frames every 500 (a period) from t = 1000; a call at 2100 is 100 after a frame boundary.
        let frames: Vec<Timed> = (0..6)
            .map(|i| Timed { time: 1000 + 500 * i, bgra: flat(255) })
            .collect();
        assert_eq!(call_phase_ms(&frames, 2100, 500), Some(0.01));
        assert_eq!(call_phase_ms(&frames, 800, 500), Some(0.03));
        assert_eq!(call_phase_ms(&[], 5, 500), None);
        // A window fading in over the frames (flat white backdrop, the window's colour at a = i / 5 over
        // all of the image): the change from the baseline is 0.4 at frame 2 (2.1 ms), 0.6 at frame 3 (3.1
        // ms) and 1.0 at the last; half way is 0.5, in the middle of those two: 2.6 ms.
        let baseline = flat(255);
        let faded: Vec<Timed> = (0..6)
            .map(|i| Timed { time: 1000 + 10_000 * i64::from(i), bgra: flat(255 - 40 * i as u8) })
            .collect();
        let t = half_change_ms(&faded, &baseline, 0).unwrap();
        assert!((t - 2.6).abs() < 0.05, "{t}");
        // Nothing changed: no half-way time.
        let still = vec![Timed { time: 1000, bgra: baseline.clone() }, Timed { time: 11_000, bgra: baseline.clone() }];
        assert!(half_change_ms(&still, &baseline, 0).is_none());
        // Correlation: a line, noise-free, and a cloud.
        let line: Vec<(f64, f64)> = (0..5).map(|i| (f64::from(i), 3.0 * f64::from(i) + 2.0)).collect();
        let (r, slope) = correlation(&line).unwrap();
        assert!((r - 1.0).abs() < 1e-9 && (slope - 3.0).abs() < 1e-9);
        assert!(correlation(&line[..2]).is_none());
        assert!(correlation(&[(1.0, 1.0), (1.0, 2.0), (1.0, 3.0)]).is_none());
    }

    #[test]
    fn statistics_of_a_series() {
        assert_eq!(min_median_max(&[]), None);
        assert_eq!(min_median_max(&[5.0, 1.0, 3.0]), Some((1.0, 3.0, 5.0)));
        let (lo, mid, hi) = min_median_max(&[f64::INFINITY, 40.0, f64::INFINITY]).unwrap();
        assert_eq!((lo, mid, hi), (40.0, f64::INFINITY, f64::INFINITY));
        assert_eq!(db_text(f64::INFINITY), "inf");
        assert_eq!(db_text(41.26), "41.3");
    }
}

//! Measurements: screen grabs of the composed desktop, the blur fit, the edge tracker and the GPU
//! counters. The numeric parts are pure functions with unit tests.

use std::process::{Command, Stdio};

use windows::Win32::{
    Foundation::HWND,
    Graphics::Gdi::{
        BitBlt, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, ReleaseDC,
        SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, CAPTUREBLT, DIB_RGB_COLORS, HBITMAP,
        HDC, HGDIOBJ, SRCCOPY,
    },
};

// ---------------------------------------------------------------------------------------
// Screen grabs
// ---------------------------------------------------------------------------------------

/// A `w x h` window onto the composed desktop, reused for every grab.
pub struct Grabber {
    screen: HDC,
    mem: HDC,
    bitmap: HBITMAP,
    old: HGDIOBJ,
    bits: *const u8,
    pub w: i32,
    pub h: i32,
}

impl Grabber {
    pub fn new(w: i32, h: i32) -> Result<Self, String> {
        // SAFETY: plain GDI calls; every handle is released in `drop`.
        unsafe {
            let screen = GetDC(None);
            let mem = CreateCompatibleDC(Some(screen));
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits = std::ptr::null_mut();
            let bitmap = CreateDIBSection(Some(mem), &info, DIB_RGB_COLORS, &mut bits, None, 0)
                .map_err(|e| format!("CreateDIBSection: {e}"))?;
            let old = SelectObject(mem, bitmap.into());
            Ok(Self { screen, mem, bitmap, old, bits: bits as *const u8, w, h })
        }
    }

    /// Copies the screen rectangle at `(x, y)` (virtual desktop, physical px) and returns its
    /// pixels, BGRA, `w * h * 4` bytes.
    pub fn grab(&self, x: i32, y: i32) -> Result<&[u8], String> {
        // SAFETY: `mem` holds the DIB section made in `new`; `bits` points at its
        // `w * h * 4` bytes, alive until `drop`.
        unsafe {
            BitBlt(self.mem, 0, 0, self.w, self.h, Some(self.screen), x, y, SRCCOPY | CAPTUREBLT)
                .map_err(|e| format!("BitBlt: {e}"))?;
            Ok(std::slice::from_raw_parts(self.bits, (self.w * self.h * 4) as usize))
        }
    }
}

impl Drop for Grabber {
    fn drop(&mut self) {
        // SAFETY: releasing what `new` made, once.
        unsafe {
            SelectObject(self.mem, self.old);
            let _ = DeleteObject(self.bitmap.into());
            let _ = DeleteDC(self.mem);
            ReleaseDC(Some(HWND::default()), self.screen);
        }
    }
}

/// Grey level of a BGRA pixel (the mean of the three channels).
pub fn grey(px: &[u8]) -> f32 {
    (px[0] as f32 + px[1] as f32 + px[2] as f32) / 3.0
}

/// One row of grey levels from a `w x 1` grab.
pub fn row_grey(bgra: &[u8]) -> Vec<f32> {
    bgra.as_chunks::<4>().0.iter().map(|p| grey(p)).collect()
}

// ---------------------------------------------------------------------------------------
// The blur fit
// ---------------------------------------------------------------------------------------

/// The error function (Abramowitz and Stegun 7.1.26, absolute error below 1.5e-7).
pub fn erf(x: f32) -> f32 {
    let t = 1.0 / (1.0 + 0.327_591_1 * x.abs());
    let poly = t
        * (0.254_829_6
            + t * (-0.284_496_74 + t * (1.421_413_8 + t * (-1.453_152_1 + t * 1.061_405_4))));
    let y = 1.0 - poly * (-x * x).exp();
    if x >= 0.0 {
        y
    } else {
        -y
    }
}

/// The normal CDF.
pub fn phi(z: f32) -> f32 {
    0.5 * (1.0 + erf(z / std::f32::consts::SQRT_2))
}

/// The first position where a rising or falling edge crosses `(lo + hi) / 2`, linearly
/// interpolated between samples; `None` when the row never crosses.
pub fn crossing(ys: &[f32], lo: f32, hi: f32) -> Option<f32> {
    let mid = 0.5 * (lo + hi);
    ys.windows(2).enumerate().find_map(|(i, w)| {
        let (a, b) = (w[0] - mid, w[1] - mid);
        (a == 0.0 || a * b < 0.0).then(|| i as f32 + if b == a { 0.0 } else { a / (a - b) })
    })
}

/// A fitted blurred step edge: `y = lo + (hi - lo) * phi((x - x0) / sigma)`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EdgeFit {
    pub sigma: f32,
    pub x0: f32,
    pub lo: f32,
    pub hi: f32,
    /// Root mean square of the residual, grey levels.
    pub rms: f32,
}

/// Least-squares fit of a blurred step to `ys` (samples at `x = 0, 1, 2, ...`). `lo` and `hi`
/// are solved linearly for each trial `(sigma, x0)`; `x0` is searched around the 50 % crossing.
/// `None` when there is no edge.
pub fn fit_edge(ys: &[f32]) -> Option<EdgeFit> {
    let n = ys.len();
    if n < 16 {
        return None;
    }
    let k = (n / 8).max(4);
    let left = ys[..k].iter().sum::<f32>() / k as f32;
    let right = ys[n - k..].iter().sum::<f32>() / k as f32;
    if (left - right).abs() < 8.0 {
        return None;
    }
    let x_mid = crossing(ys, left, right)?;
    let mut best: Option<EdgeFit> = None;
    let mut sigma = 0.3f32;
    while sigma <= 120.0 {
        let mut dx = -3.0f32;
        while dx <= 3.0 {
            let x0 = x_mid + dx;
            // y = a + b * p with p = phi(...): ordinary least squares in (a, b).
            let (mut sp, mut sy, mut spp, mut spy) = (0.0f64, 0.0f64, 0.0f64, 0.0f64);
            for (i, &y) in ys.iter().enumerate() {
                let p = phi((i as f32 - x0) / sigma) as f64;
                sp += p;
                sy += y as f64;
                spp += p * p;
                spy += p * y as f64;
            }
            let nn = n as f64;
            let det = nn * spp - sp * sp;
            if det.abs() > 1e-9 {
                let b = (nn * spy - sp * sy) / det;
                let a = (sy - b * sp) / nn;
                let mut sse = 0.0f64;
                for (i, &y) in ys.iter().enumerate() {
                    let p = phi((i as f32 - x0) / sigma) as f64;
                    let r = y as f64 - (a + b * p);
                    sse += r * r;
                }
                let rms = (sse / nn).sqrt() as f32;
                if best.is_none_or(|f| rms < f.rms) {
                    best = Some(EdgeFit {
                        sigma,
                        x0,
                        lo: a as f32,
                        hi: (a + b) as f32,
                        rms,
                    });
                }
            }
            dx += 0.5;
        }
        sigma += if sigma < 20.0 { 0.1 } else { 0.5 };
    }
    best
}

/// The 10 % to 90 % rise width of an edge row, converted to a Gaussian sigma
/// (`width = 2.5631 sigma`), without a model fit.
pub fn width_sigma(ys: &[f32]) -> Option<f32> {
    let n = ys.len();
    let k = (n / 8).max(4);
    let left = ys[..k].iter().sum::<f32>() / k as f32;
    let right = ys[n - k..].iter().sum::<f32>() / k as f32;
    let p10 = crossing(ys, left, left + (right - left) * 0.2)?; // mid of (left, 0.2) = 10 %
    let p90 = crossing(ys, left, left + (right - left) * 1.8)?; // mid of (left, 1.8) = 90 %
    Some((p90 - p10).abs() / 2.5631)
}

// ---------------------------------------------------------------------------------------
// GPU counters
// ---------------------------------------------------------------------------------------

/// Utilisation of the 3D engines and of all engines, percent, per process.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GpuUse {
    pub engine_3d: f32,
    pub all: f32,
}

/// Mean over `samples` one-second `typeperf` samples of `\GPU Engine(*)\Utilization Percentage`,
/// summed per process id. The call returns after about `samples` seconds; start it on its own
/// thread to run a phase meanwhile.
pub fn gpu_use(pids: &[u32], samples: u32) -> Result<Vec<GpuUse>, String> {
    let out = Command::new("typeperf")
        .args([r"\GPU Engine(*)\Utilization Percentage", "-si", "1", "-sc", &samples.to_string()])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .output()
        .map_err(|e| format!("typeperf: {e}"))?;
    let text = String::from_utf8_lossy(&out.stdout);
    Ok(parse_typeperf(&text, pids))
}

/// Parses `typeperf` CSV: a header of counter paths, then one row of values per sample.
pub fn parse_typeperf(text: &str, pids: &[u32]) -> Vec<GpuUse> {
    let mut lines = text.lines().filter(|l| l.starts_with('"'));
    let Some(header) = lines.next() else {
        return vec![GpuUse::default(); pids.len()];
    };
    let names: Vec<&str> = header.split("\",\"").collect();
    let mut sums = vec![GpuUse::default(); pids.len()];
    let mut rows = 0u32;
    for line in lines {
        let cells: Vec<&str> = line.split("\",\"").collect();
        if cells.len() != names.len() {
            continue; // the "Exiting" line, or a broken one
        }
        rows += 1;
        for (name, cell) in names.iter().zip(&cells).skip(1) {
            let Ok(value) = cell.trim_matches('"').trim().parse::<f32>() else {
                continue;
            };
            for (i, pid) in pids.iter().enumerate() {
                if name.contains(&format!("(pid_{pid}_")) {
                    sums[i].all += value;
                    if name.contains("engtype_3D") {
                        sums[i].engine_3d += value;
                    }
                }
            }
        }
    }
    if rows > 0 {
        for s in &mut sums {
            s.all /= rows as f32;
            s.engine_3d /= rows as f32;
        }
    }
    sums
}

#[cfg(test)]
mod tests {
    use super::*;

    fn blurred_step(n: usize, x0: f32, sigma: f32, lo: f32, hi: f32) -> Vec<f32> {
        (0..n).map(|i| lo + (hi - lo) * phi((i as f32 - x0) / sigma)).collect()
    }

    #[test]
    fn erf_matches_known_values() {
        assert!(erf(0.0).abs() < 1e-6);
        assert!((erf(1.0) - 0.842_700_8).abs() < 1e-5);
        assert!((erf(-0.5) + 0.520_499_9).abs() < 1e-5);
        assert!((phi(1.0) - 0.841_344_7).abs() < 1e-5);
    }

    #[test]
    fn the_fit_recovers_sigma_and_levels() {
        for sigma in [4.0f32, 12.5, 30.0, 44.0] {
            let ys = blurred_step(500, 251.3, sigma, 60.0, 190.0);
            let fit = fit_edge(&ys).expect("an edge");
            assert!((fit.sigma - sigma).abs() < 0.6, "sigma {sigma}: {fit:?}");
            assert!((fit.x0 - 251.3).abs() < 0.6);
            assert!((fit.lo - 60.0).abs() < 1.0 && (fit.hi - 190.0).abs() < 1.0);
        }
    }

    #[test]
    fn the_fit_works_for_a_falling_edge_and_refuses_a_flat_row() {
        let ys = blurred_step(400, 200.0, 20.0, 200.0, 50.0);
        let fit = fit_edge(&ys).unwrap();
        assert!((fit.sigma - 20.0).abs() < 0.6);
        assert!(fit_edge(&vec![100.0; 400]).is_none());
    }

    #[test]
    fn the_width_sigma_agrees_with_the_model() {
        let ys = blurred_step(600, 300.0, 30.0, 40.0, 215.0);
        let s = width_sigma(&ys).unwrap();
        assert!((s - 30.0).abs() < 1.0, "{s}");
    }

    #[test]
    fn crossing_interpolates() {
        let ys = [0.0, 0.0, 10.0, 10.0];
        assert_eq!(crossing(&ys, 0.0, 10.0), Some(1.5));
        assert_eq!(crossing(&[1.0, 1.0], 0.0, 10.0), None);
    }

    #[test]
    fn typeperf_columns_are_summed_per_process() {
        let csv = "\"(PDH-CSV 4.0)\",\"\\\\H\\GPU Engine(pid_7_luid_0_phys_0_eng_0_engtype_3D)\\Utilization Percentage\",\"\\\\H\\GPU Engine(pid_7_luid_0_phys_0_eng_1_engtype_Copy)\\Utilization Percentage\",\"\\\\H\\GPU Engine(pid_8_luid_0_phys_0_eng_0_engtype_3D)\\Utilization Percentage\"\n\
\"12/04/2026 10:00:00.1\",\"2.0\",\"1.0\",\"5.0\"\n\
\"12/04/2026 10:00:01.1\",\"4.0\",\"1.0\",\"7.0\"\n\
Exiting, please wait...\n";
        let u = parse_typeperf(csv, &[7, 8, 9]);
        assert_eq!(u[0], GpuUse { engine_3d: 3.0, all: 4.0 });
        assert_eq!(u[1], GpuUse { engine_3d: 6.0, all: 6.0 });
        assert_eq!(u[2], GpuUse::default());
    }
}

//! CPU pixel helpers of the self-tests and the frame export: BGRA diff and magenta counts, layer
//! coverage, premultiplied to straight alpha, PNG writing.

use std::path::Path;

pub(crate) struct DiffStats {
    pub(crate) changed: usize,
    pub(crate) total: usize,
    pub(crate) changed_fraction: f64,
    pub(crate) max: u8,
}

/// BGRA diff over a rect of a `width`-wide image: pixels where any channel moved by more than 8.
pub(crate) fn diff_stats(a: &[u8], b: &[u8], width: u32, rect: (u32, u32, u32, u32)) -> DiffStats {
    let (rx, ry, rw, rh) = rect;
    let (mut changed, mut max) = (0usize, 0u8);
    for y in ry..ry + rh {
        for x in rx..rx + rw {
            let i = ((y * width + x) * 4) as usize;
            let d = (0..3)
                .map(|c| a[i + c].abs_diff(b[i + c]))
                .max()
                .unwrap_or(0);
            max = max.max(d);
            if d > 8 {
                changed += 1;
            }
        }
    }
    let total = (rw * rh) as usize;
    DiffStats {
        changed,
        total,
        changed_fraction: changed as f64 / total.max(1) as f64,
        max,
    }
}

/// Fraction of the pixels of a rect (BGRA) that are pure magenta, the colour of the probe.
pub(crate) fn magenta_fraction(bgra: &[u8], width: u32, rect: (u32, u32, u32, u32)) -> f64 {
    let (rx, ry, rw, rh) = rect;
    let mut n = 0usize;
    for y in ry..ry + rh {
        for x in rx..rx + rw {
            let i = ((y * width + x) * 4) as usize;
            if bgra.len() >= i + 4 && bgra[i + 2] > 240 && bgra[i + 1] < 16 && bgra[i] > 240 {
                n += 1;
            }
        }
    }
    n as f64 / (rw * rh).max(1) as f64
}

/// (transparent, partial, opaque) pixel counts of a premultiplied layer.
pub(crate) fn layer_coverage(layer: &[u8]) -> (usize, usize, usize) {
    let (mut t, mut p, mut o) = (0, 0, 0);
    for px in layer.as_chunks::<4>().0 {
        match px[3] {
            0 => t += 1,
            255 => o += 1,
            _ => p += 1,
        }
    }
    (t, p, o)
}

/// Premultiplied RGBA to straight alpha, for viewing a layer as a PNG.
pub(crate) fn unpremultiply(layer: &[u8]) -> Vec<u8> {
    let mut out = layer.to_vec();
    for px in out.as_chunks_mut::<4>().0 {
        let a = u32::from(px[3]);
        if a > 0 && a < 255 {
            for c in &mut px[..3] {
                *c = ((u32::from(*c) * 255 + a / 2) / a).min(255) as u8;
            }
        }
    }
    out
}

pub(crate) fn save_png(path: &Path, rgba: &[u8], w: u32, h: u32) -> Result<(), String> {
    image::save_buffer(path, rgba, w, h, image::ExtendedColorType::Rgba8)
        .map_err(|e| format!("{}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unpremultiply_restores_colour() {
        let out = unpremultiply(&[50, 100, 150, 200, 9, 9, 9, 0, 1, 2, 3, 255]);
        assert_eq!(&out[..4], &[64, 128, 191, 200]);
        assert_eq!(&out[4..8], &[9, 9, 9, 0]);
        assert_eq!(&out[8..], &[1, 2, 3, 255]);
    }

    #[test]
    fn diff_counts_only_big_changes() {
        let a = vec![10u8; 4 * 4 * 4];
        let mut b = a.clone();
        b[0] = 40; // one pixel off by 30
        b[4] = 14; // one pixel off by 4, below the threshold
        let d = diff_stats(&a, &b, 4, (0, 0, 4, 4));
        assert_eq!((d.changed, d.total, d.max), (1, 16, 30));
    }
}

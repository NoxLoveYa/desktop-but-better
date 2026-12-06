//! CPU references and pixel helpers of the scene tests.

use dbb_glass::Rect;

use super::{checker, H, W};

pub fn differing(a: &[u8], b: &[u8]) -> usize {
    assert_eq!(a.len(), b.len(), "image sizes differ");
    a.iter().zip(b).filter(|(x, y)| x != y).count()
}

pub fn max_diff(a: &[u8], b: &[u8]) -> u8 {
    a.iter().zip(b).map(|(x, y)| x.abs_diff(*y)).max().unwrap()
}

/// Premultiplied layer over the backdrop on the CPU, the same rounding as the CLI's check
/// (`render::over_on_cpu`, which lives in the binary, not in the library).
pub fn over_on_cpu(layer: &[u8], backdrop: &[u8], width: u32, rect: Rect) -> Vec<u8> {
    let mut out = backdrop.to_vec();
    for y in 0..rect.h {
        for x in 0..rect.w {
            let l = ((y * rect.w + x) * 4) as usize;
            let o = (((rect.y as u32 + y) * width + rect.x as u32 + x) * 4) as usize;
            let a = u32::from(layer[l + 3]);
            for c in 0..3 {
                let v = u32::from(layer[l + c]) * 255 + u32::from(out[o + c]) * (255 - a);
                out[o + c] = ((v + 127) / 255).min(255) as u8;
            }
        }
    }
    out
}

#[derive(Default)]
pub struct LayerStats {
    pub opaque: usize,
    pub partial: usize,
    /// Pixels where rgb > alpha, which a premultiplied layer must not have.
    pub invalid_premultiplied: usize,
    /// Fully transparent pixels whose rgb is not zero.
    pub dirty_transparent: usize,
}

pub fn layer_stats(layer: &[u8]) -> LayerStats {
    let mut s = LayerStats::default();
    for px in layer.as_chunks::<4>().0 {
        match px[3] {
            0 => s.dirty_transparent += usize::from(px[..3].iter().any(|&c| c != 0)),
            255 => s.opaque += 1,
            _ => s.partial += 1,
        }
        s.invalid_premultiplied += usize::from(px[..3].iter().any(|&c| c > px[3]));
    }
    s
}

/// Crop of an RGBA image of width `width`.
pub fn crop(data: &[u8], width: u32, rect: Rect) -> Vec<u8> {
    let mut out = Vec::new();
    for y in rect.y..rect.y + rect.h as i32 {
        let start = ((y as u32 * width + rect.x as u32) * 4) as usize;
        out.extend_from_slice(&data[start..start + rect.w as usize * 4]);
    }
    out
}

// ---------------------------------------------------------------------------------------
// Content helpers
// ---------------------------------------------------------------------------------------

pub fn px(data: &[u8], x: u32, y: u32) -> [u8; 4] {
    let i = ((y * W + x) * 4) as usize;
    [data[i], data[i + 1], data[i + 2], data[i + 3]]
}

pub fn inside(r: Rect, x: u32, y: u32) -> bool {
    (r.x..r.x + r.w as i32).contains(&(x as i32)) && (r.y..r.y + r.h as i32).contains(&(y as i32))
}

/// Paints `colour` over `r` clipped to the canvas, opaque, on the CPU.
pub fn paint_rect(pixels: &mut [u8], r: Rect, colour: [u8; 4]) {
    for y in r.y.max(0)..(r.y + r.h as i32).min(H as i32) {
        for x in r.x.max(0)..(r.x + r.w as i32).min(W as i32) {
            let i = ((y as u32 * W + x as u32) * 4) as usize;
            pixels[i..i + 4].copy_from_slice(&colour);
        }
    }
}

/// Paints the checker texels at the integer position of `r` on the CPU.
pub fn paint_checker(pixels: &mut [u8], r: Rect) {
    let texels = checker();
    for y in 0..r.h {
        for x in 0..r.w {
            let i = (((r.y as u32 + y) * W + r.x as u32 + x) * 4) as usize;
            let t = ((y * r.w + x) * 4) as usize;
            pixels[i..i + 4].copy_from_slice(&texels[t..t + 4]);
        }
    }
}

pub const MAGENTA8: [u8; 4] = [255, 0, 255, 255];

/// Every pixel inside `zone` satisfies `want`; every pixel outside equals `reference`.
pub fn check_zone(
    name: &str,
    out: &[u8],
    reference: &[u8],
    zone: Rect,
    want: impl Fn(u32, u32) -> [u8; 4],
) {
    for y in 0..H {
        for x in 0..W {
            let expected = if inside(zone, x, y) {
                want(x, y)
            } else {
                px(reference, x, y)
            };
            assert_eq!(px(out, x, y), expected, "{name}: pixel {x},{y}");
        }
    }
}

pub fn solid_image(colour: [u8; 4], w: u32, h: u32) -> Vec<u8> {
    (0..w * h).flat_map(|_| colour).collect()
}

//! CPU checks on the rendered demo scenes: counts over read-back pixels, no GPU.

use std::fmt::Display;

use dbb_glass::{geom::intersect, Rect};

/// Counts the check rows that FAILED; every row prints one PASS / FAIL line.
#[derive(Default)]
pub struct Report {
    pub failed: usize,
}

impl Report {
    pub fn row(&mut self, scene: &str, check: &str, ok: bool, detail: impl Display) {
        self.failed += usize::from(!ok);
        println!(
            "{scene}: {check}: {detail} {}",
            if ok { "PASS" } else { "FAIL" }
        );
    }
}

/// `true` where a pixel of `area` (row-major, `area.w` wide) lies inside any of `bounds`.
fn coverage_mask(bounds: &[Rect], area: Rect) -> Vec<bool> {
    let mut mask = vec![false; area.w as usize * area.h as usize];
    for b in bounds {
        let Some(r) = intersect(*b, area) else {
            continue;
        };
        for y in r.y..r.y + r.h as i32 {
            let row = (y - area.y) as usize * area.w as usize;
            for x in r.x..r.x + r.w as i32 {
                mask[row + (x - area.x) as usize] = true;
            }
        }
    }
    mask
}

/// Pixels of a Composite render (the whole canvas) outside every item's bounds that differ
/// from the backdrop: must be 0.
pub fn composite_changed_outside(
    composite: &[u8],
    backdrop: &[u8],
    canvas: Rect,
    bounds: &[Rect],
) -> usize {
    let mask = coverage_mask(bounds, canvas);
    composite
        .as_chunks::<4>()
        .0
        .iter()
        .zip(backdrop.as_chunks::<4>().0)
        .zip(&mask)
        .filter(|((a, b), inside)| !**inside && a != b)
        .count()
}

/// Pixels of a Layer render (`window` sized) outside every item's bounds that are not fully
/// transparent black: must be 0.
pub fn layer_filled_outside(layer: &[u8], window: Rect, bounds: &[Rect]) -> usize {
    let mask = coverage_mask(bounds, window);
    layer
        .as_chunks::<4>()
        .0
        .iter()
        .zip(&mask)
        .filter(|(px, inside)| !**inside && **px != [0; 4])
        .count()
}

/// A pixel that must have exactly this value: canvas position and RGBA.
pub struct Expect {
    pub x: i32,
    pub y: i32,
    pub rgba: [u8; 4],
}

/// How many of `expected` differ from `pixels`, an image `width` px wide whose top-left pixel
/// sits at canvas pixel `origin` (the canvas for Composite, the window for Layer).
pub fn wrong_pixels(pixels: &[u8], origin: [i32; 2], width: u32, expected: &[Expect]) -> usize {
    expected
        .iter()
        .filter(|e| {
            let at =
                (((e.y - origin[1]) as usize * width as usize) + (e.x - origin[0]) as usize) * 4;
            pixels[at..at + 4] != e.rgba
        })
        .count()
}

/// Differing bytes of two images of the same size.
pub fn differing_bytes(a: &[u8], b: &[u8]) -> usize {
    a.iter().zip(b).filter(|(x, y)| x != y).count()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: i32, y: i32, w: u32, h: u32) -> Rect {
        Rect { x, y, w, h }
    }

    #[test]
    fn the_mask_covers_the_bounds_clipped_to_the_area() {
        let mask = coverage_mask(&[rect(-1, 1, 3, 2), rect(10, 10, 2, 2)], rect(0, 0, 4, 4));
        let want: Vec<bool> = (0..16)
            .map(|i| (i / 4 == 1 || i / 4 == 2) && i % 4 < 2)
            .collect();
        assert_eq!(mask, want);
    }

    #[test]
    fn pixels_outside_the_bounds_are_counted() {
        let backdrop = vec![9u8; 4 * 4 * 4];
        let mut composite = backdrop.clone();
        composite[0] = 1; // pixel (0, 0), inside the bounds
        composite[(3 * 4 + 3) * 4 + 1] = 1; // pixel (3, 3), outside
        let canvas = rect(0, 0, 4, 4);
        let bounds = [rect(0, 0, 2, 2)];
        assert_eq!(
            composite_changed_outside(&composite, &backdrop, canvas, &bounds),
            1
        );

        let mut layer = vec![0u8; 4 * 4 * 4];
        layer[3] = 255;
        layer[(3 * 4 + 3) * 4 + 3] = 255;
        assert_eq!(layer_filled_outside(&layer, canvas, &bounds), 1);
    }

    #[test]
    fn exact_pixels_use_canvas_coordinates() {
        // A 2x2 image whose top-left pixel sits at canvas (10, 20).
        let mut pixels = vec![0u8; 2 * 2 * 4];
        pixels[(2 + 1) * 4..][..4].copy_from_slice(&[1, 2, 3, 255]);
        let hit = Expect {
            x: 11,
            y: 21,
            rgba: [1, 2, 3, 255],
        };
        let miss = Expect {
            x: 10,
            y: 21,
            rgba: [1, 2, 3, 255],
        };
        assert_eq!(wrong_pixels(&pixels, [10, 20], 2, &[hit, miss]), 1);
    }
}

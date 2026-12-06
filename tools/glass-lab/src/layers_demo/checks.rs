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
mod tests;

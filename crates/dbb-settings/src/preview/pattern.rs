//! The fine pattern under the preview pill: thin grid lines drawn over the backdrop inside the pill's rectangle only.
//!
//! On a smooth wallpaper blur and the lens barely move a pixel. A grid of 1 px lines every 3 px (at 100 %) gives them
//! something to work on: blur melts the lines into the wallpaper's colours, the lens bends them where the pill's edge
//! is. The lines are semi-transparent ink (white on the dark scheme, black on the light one), so the wallpaper still
//! shows through. Built once per backdrop, size or scheme change; the strip draws from the cached result.

/// The grid's pitch in px at 100 % (it scales with the DPI).
const PITCH: f32 = 3.0;

/// How much of a line pixel is ink: strong enough that one blur step moves a line pixel by 40 levels or more on the
/// sample backdrop; the gaps between the lines (about 45 % of the area) are the wallpaper untouched.
const INK_ALPHA: f32 = 0.90;

/// The grid's pitch and line width in px at `ppp` pixels per point.
pub(super) fn pitch(ppp: f32) -> (u32, u32) {
    let pitch = (PITCH * ppp).round().max(2.0) as u32;
    (pitch, (pitch / 3).max(1))
}

/// Whether the centre of pixel `(x, y)` (relative to the rectangle's corner) is inside a `w` by `h` rounded rectangle of
/// corner radius `radius`.
fn inside(x: u32, y: u32, w: u32, h: u32, radius: f32) -> bool {
    let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
    let r = radius.min(w as f32 / 2.0).min(h as f32 / 2.0);
    let dx = (r - px).max(px - (w as f32 - r)).max(0.0);
    let dy = (r - py).max(py - (h as f32 - r)).max(0.0);
    dx.hypot(dy) <= r
}

/// Draws the grid onto `rgba` (straight RGBA8, `size` px) inside the rounded rectangle `rect` = `[x, y, w, h]` px of
/// corner radius `radius` px, nowhere else. The grid is anchored at the rectangle's corner, so a pill of any size shows
/// the same lines at its edges.
pub(super) fn apply(
    rgba: &mut [u8],
    size: [u32; 2],
    rect: [u32; 4],
    radius: f32,
    ppp: f32,
    light: bool,
) {
    let (pitch, width) = pitch(ppp);
    let (ink, a) = (if light { 0.0 } else { 255.0 }, INK_ALPHA);
    let [x0, y0, w, h] = rect;
    for y in y0..(y0 + h).min(size[1]) {
        for x in x0..(x0 + w).min(size[0]) {
            if (x - x0) % pitch >= width && (y - y0) % pitch >= width {
                continue;
            }
            if !inside(x - x0, y - y0, w, h, radius) {
                continue;
            }
            let px = &mut rgba[((y * size[0] + x) * 4) as usize..][..3];
            for c in px {
                *c = (f32::from(*c) * (1.0 - a) + ink * a).round() as u8;
            }
        }
    }
}

#[cfg(test)]
mod tests;

//! Which pixels of the glass take input: the glass shape and nothing else (the approach of
//! glass-preview's `hit_test.rs` and `input_window.rs`, our own code, copied here).
//!
//! The glass window is the glass plus its draw margin. Clicks on the margin must reach the
//! windows of *other programs* underneath. LB1 found that answering `WM_NCHITTEST` with
//! `HTTRANSPARENT` does not do that (Microsoft documents it as forwarding only to windows of
//! the same thread), so the input is split in two windows:
//!
//! * the visible glass window is `WS_EX_TRANSPARENT | WS_EX_LAYERED` (winit's
//!   `set_cursor_hittest(false)`): the system hit test skips it everywhere;
//! * an invisible input window (`input_window.rs`) of the same size gets a window region
//!   (`SetWindowRgn`) that is the glass shape; only the pixels inside it can be hit.
//!
//! This module is the geometry: the shape, the shape as a list of rectangles (pure,
//! unit-tested against `Shape::contains_pixel`, the one definition of "on the glass") and
//! the region built from it.

use dbb_glass::params::GlassParams;
use windows::Win32::{
    Foundation::{HWND, RECT},
    Graphics::Gdi::{
        CreateRectRgn, DeleteObject, ExtCreateRegion, SetWindowRgn, HRGN, RDH_RECTANGLES,
        RGNDATA, RGNDATAHEADER,
    },
};

/// The glass silhouette: a rounded box centred in the window.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shape {
    pub half_w: f32,
    pub half_h: f32,
    pub radius: f32,
}

impl Shape {
    pub fn from_params(p: &GlassParams) -> Self {
        Self {
            half_w: p.size_px[0] / 2.0,
            half_h: p.size_px[1] / 2.0,
            radius: p.corner_radius_px,
        }
    }

    /// Signed distance in px from the silhouette, negative inside, for a point given as its
    /// offset from the glass centre.
    pub fn sdf(&self, dx: f32, dy: f32) -> f32 {
        let r = self.radius.clamp(0.0, self.half_w.min(self.half_h));
        let qx = dx.abs() - (self.half_w - r);
        let qy = dy.abs() - (self.half_h - r);
        qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - r
    }

    /// True when pixel `(x, y)` of a `client_w` x `client_h` window (glass centred in it)
    /// lies on the glass, with half a pixel of slack so the anti-aliased rim counts.
    pub fn contains_pixel(&self, x: i32, y: i32, client_w: u32, client_h: u32) -> bool {
        let dx = x as f32 + 0.5 - (client_w / 2) as f32;
        let dy = y as f32 + 0.5 - (client_h / 2) as f32;
        self.sdf(dx, dy) <= 0.5
    }
}

/// `(left, top, right, bottom)`, right and bottom exclusive, in window pixels.
pub type Span = (i32, i32, i32, i32);

/// The glass shape inside a `w` x `h` window as a few rectangles: every pixel for which
/// `Shape::contains_pixel` is true, and no other. Rows with the same extent are merged, so a
/// rounded box gives about `radius + 1` rectangles, not one per row.
pub fn glass_spans(shape: &Shape, w: u32, h: u32) -> Vec<Span> {
    let (w, h) = (w as i32, h as i32);
    if w == 0 || h == 0 {
        return Vec::new();
    }
    let (cx, cy) = (w / 2, h / 2);
    let on = |x: i32, y: i32| shape.contains_pixel(x, y, w as u32, h as u32);
    let top = (cy - shape.half_h.ceil() as i32 - 1).max(0);
    let bottom = (cy + shape.half_h.ceil() as i32 + 2).min(h);
    let mut out: Vec<Span> = Vec::new();
    for y in top..bottom {
        // The shape is convex and symmetric about the centre column, so a row that has any
        // pixel on the glass has one of the two centre columns on it, and each side of that
        // column is one monotonic run: binary search for the edges.
        let seed = [cx, cx - 1]
            .into_iter()
            .find(|&x| (0..w).contains(&x) && on(x, y));
        let Some(seed) = seed else {
            continue;
        };
        // Left edge: the first column that is on. `lo` is off, `hi` is on.
        let left = if on(0, y) {
            0
        } else {
            let (mut lo, mut hi) = (0, seed);
            while hi - lo > 1 {
                let mid = lo + (hi - lo) / 2;
                if on(mid, y) {
                    hi = mid;
                } else {
                    lo = mid;
                }
            }
            hi
        };
        // Right edge (exclusive): one past the last column that is on. `lo` is on, `hi` is off.
        let right = if on(w - 1, y) {
            w
        } else {
            let (mut lo, mut hi) = (seed, w - 1);
            while hi - lo > 1 {
                let mid = lo + (hi - lo) / 2;
                if on(mid, y) {
                    lo = mid;
                } else {
                    hi = mid;
                }
            }
            lo + 1
        };
        match out.last_mut() {
            Some(last) if last.0 == left && last.2 == right && last.3 == y => last.3 = y + 1,
            _ => out.push((left, y, right, y + 1)),
        }
    }
    out
}

/// Sets the window region of `hwnd` to the union of `spans` (window coordinates). The system
/// owns the region afterwards.
pub fn apply_region(hwnd: HWND, spans: &[Span]) -> Result<(), String> {
    let region = build_region(spans)?;
    // SAFETY: `region` is a valid region; on success the system owns it, on failure we free it.
    let ok = unsafe { SetWindowRgn(hwnd, Some(region), true) };
    if ok == 0 {
        let _ = unsafe { DeleteObject(region.into()) };
        return Err("SetWindowRgn failed".into());
    }
    Ok(())
}

fn build_region(spans: &[Span]) -> Result<HRGN, String> {
    if spans.is_empty() {
        // SAFETY: plain GDI call.
        let empty = unsafe { CreateRectRgn(0, 0, 0, 0) };
        return if empty.is_invalid() {
            Err("CreateRectRgn failed".into())
        } else {
            Ok(empty)
        };
    }
    // RGNDATA: a 32 byte header and one 16 byte RECT per rectangle, as 32-bit words so the
    // buffer is aligned like the struct.
    let header_words = std::mem::size_of::<RGNDATAHEADER>() / 4;
    let mut words = vec![0u32; header_words + spans.len() * 4];
    let bound = spans.iter().fold(
        (i32::MAX, i32::MAX, i32::MIN, i32::MIN),
        |b, s| (b.0.min(s.0), b.1.min(s.1), b.2.max(s.2), b.3.max(s.3)),
    );
    let header = [
        std::mem::size_of::<RGNDATAHEADER>() as u32,
        RDH_RECTANGLES,
        spans.len() as u32,
        (spans.len() * std::mem::size_of::<RECT>()) as u32,
        bound.0 as u32,
        bound.1 as u32,
        bound.2 as u32,
        bound.3 as u32,
    ];
    words[..header_words].copy_from_slice(&header);
    for (i, s) in spans.iter().enumerate() {
        let at = header_words + i * 4;
        words[at] = s.0 as u32;
        words[at + 1] = s.1 as u32;
        words[at + 2] = s.2 as u32;
        words[at + 3] = s.3 as u32;
    }
    // SAFETY: `words` holds a complete RGNDATA (header plus `spans.len()` rectangles) and
    // outlives the call.
    let region = unsafe {
        ExtCreateRegion(
            None,
            (words.len() * 4) as u32,
            words.as_ptr() as *const RGNDATA,
        )
    };
    if region.is_invalid() {
        Err("ExtCreateRegion failed".into())
    } else {
        Ok(region)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DOCK: Shape = Shape {
        half_w: 200.0,
        half_h: 80.0,
        radius: 60.0,
    };

    fn covered(spans: &[Span], x: i32, y: i32) -> bool {
        spans
            .iter()
            .any(|s| x >= s.0 && x < s.2 && y >= s.1 && y < s.3)
    }

    /// The spans are exactly the pixels `contains_pixel` accepts, in a `w` x `h` window.
    fn assert_matches_shape(shape: Shape, w: u32, h: u32) {
        let spans = glass_spans(&shape, w, h);
        for y in 0..h as i32 {
            for x in 0..w as i32 {
                assert_eq!(
                    covered(&spans, x, y),
                    shape.contains_pixel(x, y, w, h),
                    "{shape:?} in {w}x{h} at ({x}, {y})"
                );
            }
        }
        for (i, a) in spans.iter().enumerate() {
            for b in &spans[i + 1..] {
                let apart = a.2 <= b.0 || b.2 <= a.0 || a.3 <= b.1 || b.3 <= a.1;
                assert!(apart, "overlapping spans {a:?} {b:?}");
            }
        }
    }

    #[test]
    fn sdf_is_signed_and_exact_on_the_straight_parts() {
        assert!((DOCK.sdf(0.0, 0.0) + 80.0).abs() < 1e-4);
        assert!(DOCK.sdf(200.0, 0.0).abs() < 1e-4);
        assert!((DOCK.sdf(210.0, 0.0) - 10.0).abs() < 1e-4);
    }

    #[test]
    fn corners_are_cut_off() {
        assert!(DOCK.sdf(199.0, 79.0) > 0.0);
        assert!(DOCK.sdf(140.0, 20.0) < 0.0);
    }

    #[test]
    fn margin_pixels_are_not_glass() {
        // 400x160 glass in a 436x196 window (18 px margin).
        let (w, h) = (436, 196);
        assert!(DOCK.contains_pixel(218, 98, w, h));
        assert!(!DOCK.contains_pixel(0, 0, w, h));
        assert!(!DOCK.contains_pixel(10, 98, w, h));
        assert!(DOCK.contains_pixel(18, 98, w, h));
        assert!(!DOCK.contains_pixel(18, 18, w, h));
    }

    #[test]
    fn shape_follows_the_params() {
        let p = GlassParams {
            size_px: [300.0, 100.0],
            corner_radius_px: 34.0,
            ..GlassParams::default()
        };
        assert_eq!(
            Shape::from_params(&p),
            Shape {
                half_w: 150.0,
                half_h: 50.0,
                radius: 34.0
            }
        );
    }

    #[test]
    fn spans_are_exactly_the_glass_pixels() {
        assert_matches_shape(DOCK, 496, 256);
        assert_matches_shape(DOCK, 497, 257);
        // A pill, square corners, a tiny glass, a wide flat bar like the top bar.
        assert_matches_shape(
            Shape {
                half_w: 100.0,
                half_h: 40.0,
                radius: 1000.0,
            },
            300,
            200,
        );
        assert_matches_shape(
            Shape {
                half_w: 50.0,
                half_h: 30.0,
                radius: 0.0,
            },
            200,
            160,
        );
        assert_matches_shape(
            Shape {
                half_w: 640.0,
                half_h: 18.5,
                radius: 12.58,
            },
            1300,
            57,
        );
    }

    #[test]
    fn spans_stay_few_and_inside_the_window() {
        let spans = glass_spans(&DOCK, 678, 438);
        assert!(spans.len() <= 2 * 63 + 3, "{}", spans.len());
        for s in &spans {
            assert!(s.0 >= 0 && s.1 >= 0 && s.2 <= 678 && s.3 <= 438 && s.0 < s.2 && s.1 < s.3);
        }
    }

    #[test]
    fn a_glass_that_fills_or_overflows_the_window_is_clipped() {
        let big = Shape {
            half_w: 300.0,
            half_h: 200.0,
            radius: 30.0,
        };
        assert_matches_shape(big, 400, 300);
    }

    #[test]
    fn empty_inputs_give_no_spans() {
        assert!(glass_spans(&DOCK, 0, 100).is_empty());
        assert!(glass_spans(&DOCK, 100, 0).is_empty());
    }
}

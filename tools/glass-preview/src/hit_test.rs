//! Which pixels of the bubble window take input: the glass shape and nothing else.
//!
//! The bubble window is the glass plus a transparent stage frame that grows with the blur
//! reach (up to 139 px each side at the tinted end). Clicks on that frame must reach the
//! windows of *other programs* underneath. Answering `WM_NCHITTEST` with `HTTRANSPARENT` does
//! not do that: Microsoft documents it as forwarding only to windows of the same thread, so
//! the click was swallowed. The input is therefore split in two windows (`input_window.rs`):
//!
//! * the visible bubble is `WS_EX_TRANSPARENT | WS_EX_LAYERED` (winit's
//!   `set_cursor_hittest(false)`): the system hit test skips it everywhere, whatever thread
//!   the window below belongs to;
//! * an invisible input window of the same size gets a window region (`SetWindowRgn`) that is
//!   the glass shape. Only the pixels inside the region can be hit.
//!
//! This module is the geometry: the shape as a list of rectangles (pure, unit-tested against
//! `Shape::contains_pixel`, the one definition of "on the glass") and the region built from it.

use windows::Win32::{
    Foundation::{HWND, RECT},
    Graphics::Gdi::{
        CreateRectRgn, DeleteObject, ExtCreateRegion, SetWindowRgn, HRGN, RDH_RECTANGLES,
        RGNDATA, RGNDATAHEADER,
    },
};

use crate::shape::Shape;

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
        let seed = [cx, cx - 1].into_iter().find(|&x| (0..w).contains(&x) && on(x, y));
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

/// Sets the window region of `hwnd` to the union of `spans` (window coordinates, shifted by
/// `offset`). The system owns the region afterwards.
pub fn apply_region(hwnd: HWND, spans: &[Span], offset: (i32, i32)) -> Result<(), String> {
    let region = build_region(spans, offset)?;
    // SAFETY: `region` is a valid region; on success the system owns it, on failure we free it.
    let ok = unsafe { SetWindowRgn(hwnd, Some(region), true) };
    if ok == 0 {
        let _ = unsafe { DeleteObject(region.into()) };
        return Err("SetWindowRgn failed".into());
    }
    Ok(())
}

fn build_region(spans: &[Span], offset: (i32, i32)) -> Result<HRGN, String> {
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
    let header_words = size_of::<RGNDATAHEADER>() / 4;
    let mut words = vec![0u32; header_words + spans.len() * 4];
    let bound = spans.iter().fold(
        (i32::MAX, i32::MAX, i32::MIN, i32::MIN),
        |b, s| (b.0.min(s.0), b.1.min(s.1), b.2.max(s.2), b.3.max(s.3)),
    );
    let header = [
        size_of::<RGNDATAHEADER>() as u32,
        RDH_RECTANGLES,
        spans.len() as u32,
        (spans.len() * size_of::<RECT>()) as u32,
        (bound.0 + offset.0) as u32,
        (bound.1 + offset.1) as u32,
        (bound.2 + offset.0) as u32,
        (bound.3 + offset.1) as u32,
    ];
    words[..header_words].copy_from_slice(&header);
    for (i, s) in spans.iter().enumerate() {
        let at = header_words + i * 4;
        words[at] = (s.0 + offset.0) as u32;
        words[at + 1] = (s.1 + offset.1) as u32;
        words[at + 2] = (s.2 + offset.0) as u32;
        words[at + 3] = (s.3 + offset.1) as u32;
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
    fn spans_are_exactly_the_glass_pixels() {
        let dock = Shape {
            half_w: 200.0,
            half_h: 80.0,
            radius: 60.0,
        };
        // Default stage, tinted stage, and odd window sizes (an odd glass or stage).
        assert_matches_shape(dock, 496, 256);
        assert_matches_shape(dock, 678, 438);
        assert_matches_shape(dock, 497, 257);
        // A scaled glass (wheel), a pill, square corners, a tiny glass.
        assert_matches_shape(
            Shape {
                half_w: 210.0,
                half_h: 84.0,
                radius: 63.0,
            },
            506,
            268,
        );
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
                half_w: 20.5,
                half_h: 12.0,
                radius: 8.0,
            },
            141,
            121,
        );
    }

    #[test]
    fn spans_stay_few_and_inside_the_window() {
        let dock = Shape {
            half_w: 200.0,
            half_h: 80.0,
            radius: 60.0,
        };
        let spans = glass_spans(&dock, 678, 438);
        // About one rectangle per row of the corner arcs, one for the straight middle.
        assert!(spans.len() <= 2 * 63 + 3, "{}", spans.len());
        for s in &spans {
            assert!(s.0 >= 0 && s.1 >= 0 && s.2 <= 678 && s.3 <= 438 && s.0 < s.2 && s.1 < s.3);
        }
        // The bounding box of the spans is the glass, centred in the window, plus the half
        // pixel of slack `contains_pixel` gives the anti-aliased rim (one pixel at most).
        let left = spans.iter().map(|s| s.0).min().unwrap();
        let right = spans.iter().map(|s| s.2).max().unwrap();
        assert_eq!((left, right), (339 - 200 - 1, 339 + 200 + 1));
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
        let shape = Shape {
            half_w: 50.0,
            half_h: 20.0,
            radius: 5.0,
        };
        assert!(glass_spans(&shape, 0, 100).is_empty());
        assert!(glass_spans(&shape, 100, 0).is_empty());
        let nothing = Shape {
            half_w: 0.0,
            half_h: 0.0,
            radius: 0.0,
        };
        assert!(glass_spans(&nothing, 100, 100).is_empty());
    }
}

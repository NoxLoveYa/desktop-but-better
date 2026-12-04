//! Which pixels of a glass window take input: the glass shape and nothing else.
//!
//! A glass window is the glass plus a transparent stage frame that grows with the blur reach
//! (up to 139 px each side at the tinted end). Clicks on that frame must reach the windows of
//! *other programs* underneath. Answering `WM_NCHITTEST` with `HTTRANSPARENT` does not do
//! that: Microsoft documents it as forwarding only to windows of the same thread, so the click
//! was swallowed. The input is therefore split in two windows:
//!
//! * the visible glass window is `WS_EX_TRANSPARENT | WS_EX_LAYERED` (winit's
//!   `set_cursor_hittest(false)`): the system hit test skips it everywhere, whatever thread
//!   the window below belongs to;
//! * an invisible input window of the same rectangle gets a window region (`SetWindowRgn`)
//!   that is the glass shape. Only the pixels inside the region can be hit.
//!
//! This module is the second half. [`glass_spans`] turns a `Shape` into rectangles (pure,
//! unit-tested against `Shape::contains_pixel`, the one definition of "on the glass"), and
//! [`HitTest`] is the state of one input window: it keeps the window in step with the glass
//! window and shapes it. Each input window owns its own `HitTest`, with no global state, so a
//! bar and a dock are two windows in one process.

use windows::Win32::{
    Foundation::{HWND, POINT, RECT},
    Graphics::Gdi::{
        ClientToScreen, CreateRectRgn, DeleteObject, ExtCreateRegion, SetWindowRgn, HRGN,
        RDH_RECTANGLES, RGNDATA, RGNDATAHEADER,
    },
};

use dbb_glass::Shape;

use crate::window::{self, Edges};

/// `(left, top, right, bottom)`, right and bottom exclusive, in window pixels.
pub type Span = (i32, i32, i32, i32);

/// The input window of one glass window: invisible, the size of the glass window, shaped like
/// the glass by a window region, so only the glass takes the drag, the wheel and the keyboard
/// focus.
///
/// The caller creates the window (no redirection bitmap and no swap chain, so DWM composes
/// nothing for it; no display affinity, nothing excluded from capture) and hands its `HWND`
/// over. The window stays the caller's: dropping a `HitTest` leaves it and its region as they
/// are.
pub struct HitTest {
    hwnd: HWND,
    /// The shape and window size the current region was made for.
    region_for: Option<(Shape, [u32; 2])>,
}

impl HitTest {
    /// Manages the region of `input`, a window the caller made. No region is set yet.
    pub fn new(input: HWND) -> Self {
        Self {
            hwnd: input,
            region_for: None,
        }
    }

    /// Makes the window cover `rect` (left, top, right, bottom) of the virtual desktop, the
    /// glass window's rect, in one `SetWindowPos`. A no-op when it already does.
    pub fn follow(&self, rect: Edges) -> Result<(), String> {
        if window::raw_window_rect(self.hwnd) == Some(rect) {
            return Ok(());
        }
        window::set_window_rect(
            self.hwnd,
            rect.0,
            rect.1,
            Some((
                (rect.2 - rect.0).max(1) as u32,
                (rect.3 - rect.1).max(1) as u32,
            )),
        )
    }

    /// Shapes the window like the glass inside a `size` window. Only does work when the shape
    /// or the window size changed (a plain move keeps the region: it is window-relative).
    pub fn shape_to(&mut self, shape: Shape, size: [u32; 2]) -> Result<(), String> {
        if self.region_for == Some((shape, size)) {
            return Ok(());
        }
        let spans = glass_spans(&shape, size[0], size[1]);
        apply_region(self.hwnd, &spans, client_offset(self.hwnd))?;
        self.region_for = Some((shape, size));
        Ok(())
    }
}

/// Where the client area starts inside the window (regions are window-relative). Zero for a
/// borderless window; asked instead of assumed.
fn client_offset(hwnd: HWND) -> (i32, i32) {
    let Some(outer) = window::raw_window_rect(hwnd) else {
        return (0, 0);
    };
    let mut origin = POINT::default();
    // SAFETY: `origin` is a live local; the call only reads and writes it.
    if !unsafe { ClientToScreen(hwnd, &mut origin) }.as_bool() {
        return (0, 0);
    }
    (origin.x - outer.0, origin.y - outer.1)
}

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

/// Sets the window region of `hwnd` to the union of `spans` (window coordinates, shifted by
/// `offset`). The system owns the region afterwards. An empty `spans` makes an empty region:
/// the window takes no input at all.
pub fn apply_region(hwnd: HWND, spans: &[Span], offset: (i32, i32)) -> Result<(), String> {
    let region = build_region(spans, offset)?;
    // SAFETY: `region` is a valid region; on success the system owns it, on failure we free it.
    let ok = unsafe { SetWindowRgn(hwnd, Some(region), true) };
    if ok == 0 {
        // SAFETY: the system did not take the region, so it is still ours to free.
        let _ = unsafe { DeleteObject(region.into()) };
        return Err("SetWindowRgn failed".into());
    }
    Ok(())
}

fn build_region(spans: &[Span], offset: (i32, i32)) -> Result<HRGN, String> {
    if spans.is_empty() {
        // SAFETY: a plain GDI call with values only.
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
    let bound = spans
        .iter()
        .fold((i32::MAX, i32::MAX, i32::MIN, i32::MIN), |b, s| {
            (b.0.min(s.0), b.1.min(s.1), b.2.max(s.2), b.3.max(s.3))
        });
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

    /// A hidden popup window of the system's own `STATIC` class: no message loop needed.
    fn hidden_window(w: i32, h: i32) -> HWND {
        use windows::{
            core::w,
            Win32::UI::WindowsAndMessaging::{CreateWindowExW, WINDOW_EX_STYLE, WS_POPUP},
        };
        // SAFETY: a plain call with constant arguments; the window is destroyed by the test.
        unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("STATIC"),
                w!("hit test"),
                WS_POPUP,
                0,
                0,
                w,
                h,
                None,
                None,
                None,
                None,
            )
        }
        .expect("a STATIC window can be created")
    }

    fn region_contains(hwnd: HWND, x: i32, y: i32) -> bool {
        use windows::Win32::Graphics::Gdi::{GetWindowRgn, PtInRegion};
        // SAFETY: the region is made here, filled by `GetWindowRgn` and freed before returning.
        unsafe {
            let region = CreateRectRgn(0, 0, 0, 0);
            let kind = GetWindowRgn(hwnd, region);
            let inside = kind.0 > 0 && PtInRegion(region, x, y).as_bool();
            let _ = DeleteObject(region.into());
            inside
        }
    }

    #[test]
    fn each_window_keeps_its_own_shape() {
        use windows::Win32::UI::WindowsAndMessaging::DestroyWindow;
        // A bar and a dock: two input windows of one process, two different shapes.
        let (bar_hwnd, dock_hwnd) = (hidden_window(400, 120), hidden_window(300, 300));
        let mut bar = HitTest::new(bar_hwnd);
        let mut dock = HitTest::new(dock_hwnd);
        let wide = Shape {
            half_w: 150.0,
            half_h: 20.0,
            radius: 20.0,
        };
        let tall = Shape {
            half_w: 20.0,
            half_h: 120.0,
            radius: 10.0,
        };
        bar.shape_to(wide, [400, 120]).unwrap();
        dock.shape_to(tall, [300, 300]).unwrap();
        // Same shape and size again is a no-op; it must not touch the other window's region.
        bar.shape_to(wide, [400, 120]).unwrap();
        for (hwnd, shape, [w, h]) in [
            (bar_hwnd, wide, [400u32, 120]),
            (dock_hwnd, tall, [300, 300]),
        ] {
            for y in (0..h as i32).step_by(7) {
                for x in (0..w as i32).step_by(7) {
                    assert_eq!(
                        region_contains(hwnd, x, y),
                        shape.contains_pixel(x, y, w, h),
                        "{shape:?} at ({x}, {y})"
                    );
                }
            }
        }
        // The wide shape's far end is on the bar and off the dock, and the reverse for the tall one.
        assert!(region_contains(bar_hwnd, 60, 60) && !region_contains(dock_hwnd, 60, 150));
        assert!(region_contains(dock_hwnd, 150, 40) && !region_contains(bar_hwnd, 200, 5));
        // SAFETY: the windows were made by `hidden_window` and are destroyed once.
        unsafe {
            let _ = DestroyWindow(bar_hwnd);
            let _ = DestroyWindow(dock_hwnd);
        }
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

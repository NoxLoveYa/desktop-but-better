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

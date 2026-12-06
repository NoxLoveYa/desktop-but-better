use super::place::Applied;
use super::*;
use windows::Win32::Graphics::Dwm::{DWM_TNP_OPACITY, DWM_TNP_RECTDESTINATION, DWM_TNP_VISIBLE};

fn r(left: i32, top: i32, right: i32, bottom: i32) -> Rect {
    Rect {
        left,
        top,
        right,
        bottom,
    }
}

fn shown(dest: Rect, opacity: u8) -> Placement {
    Placement::Shown { dest, opacity }
}

fn applied(dest: Rect, opacity: u8) -> Applied {
    Applied::Shown { dest, opacity }
}

// --- change detection -------------------------------------------------------------------------------------------------

#[test]
fn the_first_placement_is_always_told() {
    let dest = r(0, 0, 200, 125);
    assert_eq!(
        Applied::Never.tell(shown(dest, 255)),
        Some(applied(dest, 255))
    );
    assert_eq!(
        Applied::Never.tell(Placement::Hidden),
        Some(Applied::Hidden)
    );
}

#[test]
fn a_second_identical_placement_tells_dwm_nothing() {
    let dest = r(10, 20, 210, 145);
    assert_eq!(applied(dest, 255).tell(shown(dest, 255)), None);
    assert_eq!(Applied::Hidden.tell(Placement::Hidden), None);
}

#[test]
fn a_moved_or_faded_thumbnail_is_told() {
    let dest = r(10, 20, 210, 145);
    let moved = r(10, 30, 210, 155);
    assert_eq!(
        applied(dest, 255).tell(shown(moved, 255)),
        Some(applied(moved, 255))
    );
    assert_eq!(
        applied(dest, 255).tell(shown(dest, 128)),
        Some(applied(dest, 128))
    );
}

#[test]
fn hiding_and_showing_again_is_told_each_time() {
    let dest = r(0, 0, 100, 60);
    assert_eq!(
        applied(dest, 255).tell(Placement::Hidden),
        Some(Applied::Hidden)
    );
    assert_eq!(
        Applied::Hidden.tell(shown(dest, 255)),
        Some(applied(dest, 255))
    );
}

#[test]
fn the_request_of_a_shown_thumbnail_carries_the_rectangle_and_whole_frame() {
    let dest = r(4, 5, 104, 65);
    let p = applied(dest, 200).properties();
    // The struct is packed: copy the fields out before comparing.
    let (flags, rc, opacity) = (p.dwFlags, p.rcDestination, p.opacity);
    let (visible, client_only) = (p.fVisible, p.fSourceClientAreaOnly);
    assert_eq!(flags & DWM_TNP_RECTDESTINATION, DWM_TNP_RECTDESTINATION);
    assert_eq!(flags & DWM_TNP_OPACITY, DWM_TNP_OPACITY);
    assert_eq!(flags & DWM_TNP_VISIBLE, DWM_TNP_VISIBLE);
    assert_eq!((rc.left, rc.top, rc.right, rc.bottom), (4, 5, 104, 65));
    assert_eq!(opacity, 200);
    assert!(visible.as_bool());
    assert!(!client_only.as_bool());
}

#[test]
fn the_request_of_a_hidden_thumbnail_only_clears_the_visible_flag() {
    let p = Applied::Hidden.properties();
    let (flags, visible) = (p.dwFlags, p.fVisible);
    assert_eq!(flags, DWM_TNP_VISIBLE);
    assert!(!visible.as_bool());
}

// --- rectangle math ---------------------------------------------------------------------------------------------------

#[test]
fn a_source_smaller_than_the_box_is_centred_and_never_scaled_up() {
    let within = r(100, 50, 356, 210); // 256 x 160
    let got = fit((120, 80), within);
    assert_eq!((got.width(), got.height()), (120, 80));
    assert_eq!(got, r(168, 90, 288, 170));
}

#[test]
fn a_wide_source_fills_the_width() {
    let within = r(0, 0, 256, 160);
    let got = fit((1920, 1080), within);
    assert_eq!(got.width(), 256);
    assert_eq!(got.height(), 144); // 256 * 1080 / 1920
    assert_eq!((got.left, got.top), (0, 8)); // centred vertically
}

#[test]
fn a_tall_source_fills_the_height() {
    let within = r(0, 0, 256, 160);
    let got = fit((600, 1200), within);
    assert_eq!(got.height(), 160);
    assert_eq!(got.width(), 80);
    assert_eq!((got.left, got.top), (88, 0));
}

#[test]
fn the_aspect_ratio_is_kept_within_a_pixel() {
    let within = r(0, 0, 160, 100);
    for source in [
        (1920, 1080),
        (1366, 768),
        (800, 600),
        (3440, 1440),
        (333, 777),
    ] {
        let got = fit(source, within);
        assert!(within.covers(&got), "{source:?} -> {got:?}");
        let want = f64::from(source.1) / f64::from(source.0);
        let have = f64::from(got.height()) / f64::from(got.width());
        // One pixel of rounding on the shorter side.
        let slack = 1.0 / f64::from(got.width().min(got.height()));
        assert!((want - have).abs() <= want * slack + slack, "{source:?}");
    }
}

#[test]
fn a_source_that_exactly_fills_the_box_is_not_changed() {
    let within = r(0, 0, 200, 125);
    assert_eq!(fit((200, 125), within), within);
}

#[test]
fn a_degenerate_source_or_box_gives_an_empty_rectangle_in_the_middle() {
    let within = r(0, 0, 100, 60);
    let got = fit((0, 50), within);
    assert_eq!((got.width(), got.height()), (0, 0));
    assert_eq!((got.left, got.top), (50, 30));
    let empty = r(10, 10, 10, 10);
    assert_eq!(fit((50, 50), empty).width(), 0);
}

#[test]
fn a_very_thin_source_keeps_at_least_one_pixel() {
    let got = fit((10_000, 3), r(0, 0, 100, 100));
    assert_eq!(got.width(), 100);
    assert_eq!(got.height(), 1);
}

// --- windows ----------------------------------------------------------------------------------------------------------

#[test]
fn a_layer_can_be_made_and_destroyed() {
    let screen = r(-30_000, -30_000, -29_800, -29_900);
    let layer = ThumbLayer::new(screen).expect("a window");
    assert_ne!(layer.hwnd(), 0);
    assert_eq!(layer.rect(), screen);
    drop(layer);
}

#[test]
fn a_layer_moves_without_showing() {
    let mut layer = ThumbLayer::new(r(-30_000, -30_000, -29_900, -29_950)).expect("a window");
    let to = r(-30_000, -30_000, -29_800, -29_900);
    layer.set_rect(to);
    assert_eq!(layer.rect(), to);
}

/// DWM may refuse a thumbnail of a window that was never shown (the test then ends); when it takes it, placing it twice
/// asks DWM once, and dropping it unregisters it.
#[test]
fn a_thumbnail_of_another_layer_registers_and_places() {
    let dest = ThumbLayer::new(r(-30_000, -30_000, -29_800, -29_900)).expect("a window");
    let src = ThumbLayer::new(r(-30_000, -29_800, -29_800, -29_700)).expect("a window");
    let Ok(mut t) = Thumbnail::register(dest.hwnd(), src.hwnd()) else {
        return;
    };
    let p = shown(r(0, 0, 100, 50), 255);
    assert!(t.place(p));
    assert!(!t.place(p));
    assert!(t.hide());
    assert!(!t.hide());
    drop(t);
}

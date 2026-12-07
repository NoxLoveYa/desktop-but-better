use super::*;

fn r(l: i32, t: i32, rr: i32, b: i32) -> Rect {
    Rect {
        left: l,
        top: t,
        right: rr,
        bottom: b,
    }
}

fn facts() -> WindowFacts {
    WindowFacts {
        visible: true,
        minimised: false,
        cloaked: false,
        layered_alpha: None,
    }
}

#[test]
fn a_plain_visible_window_is_thumbnailed_at_full_opacity() {
    assert_eq!(facts().skip_reason(), None);
    assert_eq!(facts().opacity(), 255);
}

#[test]
fn every_reason_has_words() {
    assert!(SkipReason::LayeredAlphaZero.describe().contains("alpha 0"));
    assert_eq!(SkipReason::Minimised.describe(), "minimised");
}

#[test]
fn windows_dwm_does_not_compose_are_skipped() {
    let hidden = WindowFacts {
        visible: false,
        ..facts()
    };
    assert_eq!(hidden.skip_reason(), Some(SkipReason::NotVisible));
    let iconic = WindowFacts {
        minimised: true,
        ..facts()
    };
    assert_eq!(iconic.skip_reason(), Some(SkipReason::Minimised));
    let cloaked = WindowFacts {
        cloaked: true,
        ..facts()
    };
    assert_eq!(cloaked.skip_reason(), Some(SkipReason::Cloaked));
    // Not visible wins over the other reasons (the order is the rule's).
    let all = WindowFacts {
        visible: false,
        minimised: true,
        cloaked: true,
        ..facts()
    };
    assert_eq!(all.skip_reason(), Some(SkipReason::NotVisible));
}

#[test]
fn a_layered_window_is_skipped_at_alpha_0_and_kept_with_its_opacity_otherwise() {
    let layered = |alpha| WindowFacts {
        layered_alpha: Some(alpha),
        ..facts()
    };
    assert_eq!(layered(0).skip_reason(), Some(SkipReason::LayeredAlphaZero));
    assert_eq!(layered(0).opacity(), 0);
    for alpha in [1u8, 128, 254, 255] {
        assert_eq!(layered(alpha).skip_reason(), None);
        assert_eq!(layered(alpha).opacity(), alpha);
    }
}

#[test]
fn per_pixel_alpha_and_colour_key_windows_are_shown_at_full_opacity() {
    // `layered_alpha` is None when LWA_ALPHA is not in effect: alpha 0 in the attribute of a
    // window that uses a colour key does not hide it.
    assert_eq!(facts().skip_reason(), None);
    assert_eq!(facts().opacity(), 255);
}

#[test]
fn the_desktop_window_is_not_layered() {
    let desktop = unsafe { windows::Win32::UI::WindowsAndMessaging::GetDesktopWindow() };
    assert_eq!(layered_opacity(desktop.0 as isize), 255);
}

#[test]
fn the_no_preview_placeholder_is_told_from_a_real_window() {
    let tiny = r(0, 0, 16, 16);
    assert!(is_placeholder((200, 109), tiny));
    // Seen on build 26300 on 2026-12-06: the Tao windows of BetterMic and BetterCam report 200x110.
    assert!(is_placeholder((200, 110), tiny));
    assert!(!is_placeholder((200, 113), tiny) && !is_placeholder((197, 109), tiny));
    // Real windows report their own size (less the invisible border).
    assert!(!is_placeholder((2560, 1392), r(-8, -8, 2568, 1400)));
    assert!(!is_placeholder((16, 16), tiny));
    // A genuine 200x109 window (or one whose frame is that size) is not hidden.
    assert!(!is_placeholder((200, 109), r(0, 0, 200, 109)));
    assert!(!is_placeholder((200, 109), r(0, 0, 214, 117)));
}

#[test]
fn a_source_bigger_than_its_window_is_the_no_preview_picture_whatever_its_size() {
    let tiny = r(0, 0, 16, 16);
    // The placeholder of any size on any run (200x109, 200x110, 200x111 ...) behind a 16x16 window.
    assert!(is_bigger_than_window((200, 109), tiny));
    assert!(is_bigger_than_window((200, 111), tiny));
    assert!(is_bigger_than_window((33, 16), tiny));
    // A real window reports its frame less the invisible border, never more than 16 px over.
    assert!(!is_bigger_than_window((16, 16), tiny));
    assert!(!is_bigger_than_window((2560, 1392), r(-8, -8, 2568, 1400)));
    assert!(!is_bigger_than_window((2576, 1408), r(0, 0, 2560, 1392)));
    // A DPI-virtualised window reports a smaller source, not a bigger one.
    assert!(!is_bigger_than_window((1280, 720), r(0, 0, 1920, 1080)));
}

#[test]
fn styles_decide_whether_a_window_can_occlude() {
    assert!(is_opaque_style(0));
    assert!(!is_opaque_style(WS_EX_LAYERED.0));
    assert!(!is_opaque_style(WS_EX_NOREDIRECTIONBITMAP.0));
    assert!(!is_opaque_style(WS_EX_TRANSPARENT.0));
}

struct Entry(isize, Rect);

impl HasRect for Entry {
    fn hwnd(&self) -> isize {
        self.0
    }
    fn rect(&self) -> Rect {
        self.1
    }
}

/// The windows that stay when everything below the occluder is cut (all of them when there is none).
fn after_cut(list: &[Entry], visible: &Rect, opaque: impl Fn(isize) -> bool) -> Vec<isize> {
    let from = occluder_index(list, visible, |e| opaque(e.0)).unwrap_or(0);
    list[from..].iter().map(|e| e.0).collect()
}

#[test]
fn an_opaque_window_that_covers_the_region_culls_what_is_below() {
    let e = |h, l, t, rr, b| Entry(h, r(l, t, rr, b));
    let visible = r(0, 0, 100, 40);
    // Bottom to top: a full-size window, a bigger one, a partial one, an exact cover.
    let list = || {
        vec![
            e(1, 0, 0, 500, 500),
            e(2, -5, -5, 300, 300),
            e(3, 10, 0, 60, 40),
            e(4, 0, 0, 100, 40),
        ]
    };
    // Everything opaque: the topmost cover (4) hides all below it.
    assert_eq!(after_cut(&list(), &visible, |_| true), vec![4]);
    // 4 is translucent: the next cover down (2) is the cut.
    assert_eq!(after_cut(&list(), &visible, |h| h != 4), vec![2, 3, 4]);
    // Nothing both covers and is opaque: nothing is culled.
    assert_eq!(after_cut(&list(), &visible, |_| false), vec![1, 2, 3, 4]);
    // A window that stops one pixel short does not cover.
    let short = vec![e(1, 0, 0, 99, 40), e(2, 5, 5, 20, 20)];
    assert_eq!(after_cut(&short, &visible, |_| true), vec![1, 2]);
}

#[test]
fn a_frame_based_cull_keeps_a_superset_of_the_rect_only_cull() {
    let e = |h, l, t, rr, b| Entry(h, r(l, t, rr, b));
    let visible = r(0, 0, 100, 40);
    let list = || {
        vec![
            e(1, 0, 0, 500, 500),
            e(2, -5, -5, 300, 300),
            e(3, 10, 0, 60, 40),
            e(4, 0, 0, 100, 40),
        ]
    };
    // Frames: the rect less a 7 px invisible border (window 2 then misses the region's top edge), rounded corners.
    let frame_of = |h: isize| {
        let b = list().into_iter().find(|x| x.0 == h).unwrap().1;
        r(b.left + 7, b.top + 7, b.right - 7, b.bottom - 7)
    };
    let by_frame = |h: isize| frame_covers(frame_of(h), false, 16, &visible);
    let all = after_cut(&list(), &visible, |_| true);
    let kept = after_cut(&list(), &visible, by_frame);
    assert!(all.iter().all(|h| kept.contains(h)), "{kept:?} vs {all:?}");
    // Here no frame covers the region: nothing is culled at all.
    assert_eq!(kept, vec![1, 2, 3, 4]);
    // Frames equal to the rects, square: the same cut as the rect-only rule.
    let rect_of = |h: isize| list().into_iter().find(|x| x.0 == h).unwrap().1;
    let square = |h: isize| frame_covers(rect_of(h), true, 0, &visible);
    assert_eq!(after_cut(&list(), &visible, square), all);
}

#[test]
fn negative_coordinates_cover_like_positive_ones() {
    // A monitor left of the primary one: the bar is the top strip of it.
    let bar = r(-2560, 0, 0, 40);
    let frame = r(-2560, 0, 0, 1440);
    assert!(frame_covers(frame, true, 0, &bar));
    assert!(!frame_covers(frame, false, 16, &bar));
}

#[test]
fn an_odd_small_frame_clamps_the_corner_to_half_its_shorter_side() {
    let frame = r(0, 0, 21, 21);
    // The corner is cut to 10: the centre pixel and a one pixel wide strip through it clear the corner squares.
    assert!(frame_covers(frame, false, 16, &r(10, 10, 11, 11)));
    assert!(frame_covers(frame, false, 16, &r(9, 10, 12, 11)));
    // One pixel further in on both axes reaches a corner square.
    assert!(!frame_covers(frame, false, 16, &r(9, 9, 12, 12)));
}

#[test]
fn the_corner_square_scales_with_the_dpi() {
    assert_eq!(corner_size(96), 16);
    assert_eq!(corner_size(144), 24);
    assert_eq!(corner_size(192), 32);
    // Unknown DPI counts as 96.
    assert_eq!(corner_size(0), 16);
}

#[test]
fn a_maximised_window_covers_the_region() {
    // The bar: top strip of a 2560-wide monitor, under a maximised window whose frame is the monitor.
    let bar = r(0, 0, 2560, 40);
    let frame = r(0, 0, 2560, 1400);
    assert!(frame_covers(frame, true, 32, &bar));
    // A corner of 0 is the same thing for any window that is not rounded.
    assert!(frame_covers(frame, false, 0, &bar));
}

#[test]
fn an_invisible_border_does_not_cover_the_region() {
    // GetWindowRect would say yes (-7..); the visible frame starts at 0, 10 px below the top of the region.
    let bar = r(100, 0, 700, 40);
    let window_rect = r(93, -7, 800, 500);
    let frame = r(100, 10, 793, 493);
    assert!(window_rect.covers(&bar));
    assert!(!frame_covers(frame, false, 16, &bar));
    assert!(!frame_covers(frame, true, 0, &bar));
}

#[test]
fn a_region_touching_a_rounded_corner_is_not_covered() {
    let frame = r(0, 0, 1000, 800);
    // Inside the frame, but its top-left reaches the 16 px corner square.
    assert!(!frame_covers(frame, false, 16, &r(0, 0, 500, 40)));
    assert!(!frame_covers(frame, false, 16, &r(500, 0, 1000, 40)));
    assert!(!frame_covers(frame, false, 16, &r(0, 760, 1000, 800)));
    assert!(!frame_covers(frame, false, 16, &r(15, 15, 500, 40)));
    // Just outside the corner squares: covered. A region that clears the top rows is covered too.
    assert!(frame_covers(frame, false, 16, &r(16, 0, 984, 40)));
    assert!(frame_covers(frame, false, 16, &r(0, 16, 1000, 784)));
    assert!(frame_covers(frame, false, 16, &r(0, 16, 500, 40)));
    // Not even the frame.
    assert!(!frame_covers(frame, false, 16, &r(0, 0, 1001, 40)));
}

#[test]
fn a_frame_without_area_covers_nothing() {
    let bar = r(0, 0, 100, 40);
    assert!(!frame_covers(r(0, 0, 0, 0), true, 16, &bar));
    assert!(!frame_covers(r(0, 0, 100, 0), false, 16, &bar));
    // Inverted frames, with a negative corner: no panic, nothing covered.
    assert!(!frame_covers(r(100, 100, 0, 0), false, 16, &bar));
    assert!(!frame_covers(r(100, 100, 0, 0), true, -5, &bar));
    assert!(!frame_covers(
        r(0, 0, 200, 200),
        false,
        -5,
        &r(10, 10, 5, 5)
    ));
    // A frame smaller than two corners cuts them down to half its shorter side.
    assert!(!frame_covers(r(0, 0, 20, 20), false, 16, &r(0, 0, 20, 20)));
}

#[test]
fn the_border_is_a_pixel_at_96_dpi_and_scales_up() {
    assert_eq!(border_size(96), 1);
    assert_eq!(border_size(0), 1, "unknown DPI counts as 96");
    assert_eq!(border_size(97), 2);
    assert_eq!(border_size(144), 2);
    assert_eq!(border_size(192), 2);
    assert_eq!(border_size(193), 3);
    let frame = r(100, 100, 500, 400);
    // The region stays out of the ring: one pixel in from every edge is fine, on the edge is not.
    assert!(inside_border(&frame, 1, &r(101, 101, 499, 399)));
    assert!(!inside_border(&frame, 1, &r(100, 150, 200, 200)));
    assert!(!inside_border(&frame, 1, &r(150, 100, 200, 200)));
    assert!(!inside_border(&frame, 1, &r(150, 150, 500, 200)));
    assert!(!inside_border(&frame, 1, &r(150, 150, 200, 400)));
    assert!(inside_border(&frame, 0, &frame));
    assert!(
        inside_border(&frame, -3, &frame),
        "a negative border counts as none"
    );
}

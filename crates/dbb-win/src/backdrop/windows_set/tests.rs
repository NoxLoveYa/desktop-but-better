use super::*;

fn rules<'a>(animating: &'a dyn Fn(isize) -> bool) -> Rules<'a> {
    Rules {
        animating,
        occlusion_cull: true,
        shadows: true,
        include: None,
        skip_process: None,
    }
}

/// A list entry at `rect` with the DPI of a 100 % monitor, not maximised.
fn judged(hwnd: isize, rect: Rect) -> Judged {
    Judged {
        entry: WinEntry {
            hwnd,
            rect,
            culled: false,
        },
        dpi: 96,
        zoomed: false,
    }
}

#[test]
fn a_window_is_left_out_when_listed_or_when_its_process_is_skipped() {
    let process_of = |h: isize| if h < 100 { 7 } else { 8 };
    // Listed: left out whatever the process rule says.
    assert!(is_left_out(5, &[5], None, process_of));
    assert!(is_left_out(500, &[500], Some(7), process_of));
    // Not listed, no process skipped: only the list counts (a bar's own list).
    assert!(!is_left_out(6, &[5], None, process_of));
    // A process skipped: every window of it, listed or not, made before or after the list was; others stay.
    assert!(
        is_left_out(6, &[5], Some(7), process_of),
        "a window made after the list was"
    );
    assert!(
        !is_left_out(500, &[5], Some(7), process_of),
        "another program's window"
    );
    // A window that is gone has process 0: kept, nothing of ours.
    assert!(!is_left_out(9, &[], Some(7), |_| 0));
    // The process is asked only when one is skipped.
    assert!(!is_left_out(9, &[], None, |_| panic!("not asked")));
}

#[test]
fn a_window_that_is_gone_has_no_process() {
    assert_eq!(window_process(1), 0);
}

#[test]
fn the_desktop_has_windows() {
    let all = top_level_windows();
    assert!(!all.is_empty());
    assert!(all.iter().all(|&h| h != 0));
}

#[test]
fn a_mirror_that_is_not_in_the_z_order_has_nothing_behind_it() {
    let region = Region {
        x: 0,
        y: 0,
        w: 100,
        h: 50,
    };
    let none = |_| false;
    let found = behind(1, region, &[], &rules(&none));
    assert!(found.entries.is_empty() && found.order.is_empty());
}

#[test]
fn a_window_that_is_gone_has_no_rect_and_the_default_margin() {
    assert_eq!(window_rect(1), None);
    assert_eq!(frame_bounds(1), None);
    let visible = Rect {
        left: 0,
        top: 0,
        right: 100,
        bottom: 40,
    };
    assert!(!hides_region(&judged(1, visible), &visible, None));
    let screen = RegionScreen {
        rect: visible,
        dpi: 96,
    };
    assert!(!hides_region(&judged(1, visible), &visible, Some(&screen)));
    assert_eq!(window_margin(1, true), shadow_margin(96));
    assert_eq!(window_margin(1, false), Margin::ZERO);
    assert_eq!(window_dpi(1), 0);
}

#[test]
fn a_window_whose_dwm_frame_fails_is_judged_by_its_rectangle_only_when_it_fills_the_monitor() {
    let rect = |l, t, r, b| Rect {
        left: l,
        top: t,
        right: r,
        bottom: b,
    };
    let monitor = rect(0, 0, 2560, 1440);
    let dwm = rect(10, 10, 500, 400);
    // DWM's frame wins, and the rectangle is not even asked for.
    assert_eq!(
        judged_frame(Some(dwm), || panic!("not asked"), Some(&monitor)),
        Some(dwm)
    );
    // A game: no frame from DWM, a rectangle that fills the monitor.
    assert_eq!(
        judged_frame(None, || Some(monitor), Some(&monitor)),
        Some(monitor)
    );
    // An ordinary window's rectangle holds the invisible resize border: never used without DWM's frame.
    assert_eq!(judged_frame(None, || Some(dwm), Some(&monitor)), None);
    assert_eq!(judged_frame(None, || Some(monitor), None), None);
    assert_eq!(judged_frame(None, || None, Some(&monitor)), None);
    // An empty frame judges nothing.
    assert_eq!(judged_frame(Some(rect(5, 5, 5, 9)), || None, None), None);
}

#[test]
fn the_shadow_counts_as_part_of_the_window_only_when_asked() {
    let rect = Rect {
        left: 100,
        top: 100,
        right: 200,
        bottom: 200,
    };
    assert_eq!(reach(1, rect, false), rect);
    assert_eq!(reach(1, rect, true), shadow_margin(96).grow(rect));
}

#[test]
fn a_window_that_misses_the_region_costs_no_fidelity_query() {
    let clip = Rect {
        left: 0,
        top: 0,
        right: 100,
        bottom: 50,
    };
    let window = |left: i32| Rect {
        left,
        top: 0,
        right: left + 200,
        bottom: 300,
    };
    let margin = shadow_margin(96);
    let never =
        || -> bool { panic!("the DWM query must not run for a window that misses the region") };
    // Far away, and gone: no query.
    assert_eq!(
        entry_if_reaching(5, Some(window(5_000)), margin, &clip, never),
        None
    );
    assert_eq!(entry_if_reaching(5, None, margin, &clip, never), None);
    // Only the shadow reaches the region: the query runs and decides.
    let shadow_only = window(100 + margin.left - 1);
    let listed = entry_if_reaching(5, Some(shadow_only), margin, &clip, || false);
    assert_eq!(
        listed,
        Some(WinEntry {
            hwnd: 5,
            rect: shadow_only,
            culled: false
        })
    );
    assert_eq!(
        entry_if_reaching(5, Some(shadow_only), margin, &clip, || true),
        None
    );
    // One pixel more and the shadow misses too.
    let missed = window(100 + margin.left);
    assert_eq!(
        entry_if_reaching(5, Some(missed), margin, &clip, never),
        None
    );
}

#[test]
fn touches_counts_the_shadow_only_when_asked() {
    let clip = Rect {
        left: 0,
        top: 0,
        right: 100,
        bottom: 50,
    };
    let near = Rect {
        left: 110,
        top: 0,
        right: 300,
        bottom: 300,
    };
    assert!(!touches(1, near, false, &clip));
    assert!(touches(1, near, true, &clip));
}

#[test]
fn the_visible_region_is_the_part_on_a_monitor() {
    let region = Region {
        x: 10,
        y: 10,
        w: 100,
        h: 40,
    };
    let visible = visible_region(region);
    assert!(region.rect().covers(&visible));
    assert!(visible.width() > 0 && visible.height() > 0);
}

#[test]
fn a_window_that_is_gone_is_no_cover_and_a_cover_that_is_not_asked_costs_no_query() {
    let never = |_: isize| false;
    let visible = Rect {
        left: 0,
        top: 0,
        right: 100,
        bottom: 40,
    };
    let gone = judged(1, visible);
    assert_eq!(cover_shape(&gone, &visible, None, &never), None, "no frame");
    let screen = RegionScreen {
        rect: visible,
        dpi: 96,
    };
    assert_eq!(cover_shape(&gone, &visible, Some(&screen), &never), None);
    // A window that fades, moves or has no content is no cover before any OS call.
    assert_eq!(cover_shape(&gone, &visible, Some(&screen), &|_| true), None);
}

#[test]
fn the_corner_of_a_cover_follows_the_larger_dpi_and_square_windows_have_none() {
    let screen = |dpi| RegionScreen {
        rect: Rect {
            left: 0,
            top: 0,
            right: 100,
            bottom: 40,
        },
        dpi,
    };
    let corner = |dpi, screen: Option<&RegionScreen>| corner_size(drawn_dpi(dpi, screen));
    assert_eq!(corner(96, None), 16);
    assert_eq!(corner(144, None), 24);
    // A window at 96 DPI on a 150 % monitor is drawn at the monitor's scale.
    assert_eq!(corner(96, Some(&screen(144))), 24);
    assert_eq!(corner(192, Some(&screen(144))), 32);
    assert_eq!(corner(0, Some(&screen(0))), 16);
    // A frame that covers the monitor is fullscreen: square, whatever the handle says.
    let frame = Rect {
        left: 0,
        top: 0,
        right: 100,
        bottom: 40,
    };
    assert!(is_square(false, &frame, Some(&screen(96))));
    assert!(!is_square(false, &frame, None));
    assert!(is_square(true, &frame, None), "maximised");
}

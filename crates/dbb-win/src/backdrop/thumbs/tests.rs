use super::*;

fn r(l: i32, t: i32, rr: i32, b: i32) -> Rect {
    Rect {
        left: l,
        top: t,
        right: rr,
        bottom: b,
    }
}

fn region() -> Region {
    Region {
        x: 100,
        y: 50,
        w: 400,
        h: 100,
    }
}

#[test]
fn an_empty_set_has_nothing_and_remembers_its_region() {
    let mut set = ThumbSet::new(1, region(), true);
    assert!(!set.contains(1) && set.is_empty());
    assert_eq!(set.region(), region());
    let moved = Region { x: 7, ..region() };
    set.set_region(moved);
    assert_eq!(set.region(), moved);
    assert!(!set.move_window(1, r(0, 0, 1, 1)));
    assert!(!set.remove(1) && set.info(1).is_none());
    // Applying the empty list registers nothing and needs no window.
    assert_eq!(set.apply(&[], &Posing::none()), 0);
    assert_eq!(set.update_poses(&Posing::none()), 0);
    set.clear();
}

#[test]
fn a_posed_window_keeps_its_source_and_scales_its_destination_about_the_anchor() {
    let m = Margin {
        left: 48,
        top: 40,
        right: 48,
        bottom: 88,
    };
    let window = r(200, 100, 400, 300);
    let (src, plain) = layout_thumbnail(window, m, region()).unwrap();
    // The identity pose is the plain layout.
    let identity = Pose::scaled(1.0, (250.0, 120.0), 1.0);
    assert_eq!(
        layout_posed(window, m, region(), Some(&identity)),
        Some((src, plain))
    );
    assert_eq!(layout_posed(window, m, region(), None), Some((src, plain)));
    // Half size about the top-left of the grown rectangle (152, 60): the same source, a
    // destination of half the size whose corner stays put.
    let half = Pose::scaled(0.5, (152.0, 60.0), 1.0);
    let (src2, dst2) = layout_posed(window, m, region(), Some(&half)).unwrap();
    assert_eq!(src2, src);
    assert_eq!((dst2.left, dst2.top), (152 - 100, 60 - 50));
    assert_eq!((dst2.width(), dst2.height()), (148, 164));
    // Scaled out of the region: no thumbnail (the plain window reaches it).
    let gone = Pose::scaled(0.01, (-5000.0, -5000.0), 1.0);
    assert!(layout_posed(window, m, region(), Some(&gone)).is_none());
}

#[test]
fn a_rebuild_that_would_register_a_leaving_window_again_is_seen() {
    let leaving = |h: isize| h == 3;
    // The same order, or only windows above it changing: its thumbnail stays registered.
    assert!(!drops_leaving(&[1, 2, 3], &[1, 2, 3], leaving));
    assert!(!drops_leaving(&[1, 2, 3], &[1, 2, 3, 4], leaving));
    assert!(!drops_leaving(&[1, 2, 3, 5], &[1, 2, 3, 6], leaving));
    // A window that was raised under it (closing the foreground window activates the next
    // one): the common bottom ends before the leaving window, which would be unregistered and
    // registered again.
    assert!(drops_leaving(&[1, 2, 3], &[2, 1, 3], leaving));
    assert!(drops_leaving(&[1, 2, 3], &[], leaving));
    // A window that is gone is unregistered by itself, without a change of the order above it.
    assert!(!drops_leaving(&[1, 2, 3], &[1, 3], leaving));
    assert!(!drops_leaving(&[1, 2, 3], &[2, 3], leaving));
    // A window that is gone and leaving itself is still dropped.
    assert!(drops_leaving(&[1, 2, 3], &[1, 2], leaving));
    // The order of what is left decides.
    assert!(drops_leaving(&[1, 2, 3], &[3, 2], leaving));
    assert!(drops_leaving(&[9, 1, 2, 3], &[2, 1, 3], leaving));
    // Nothing leaving: any change is fine.
    assert!(!drops_leaving(&[1, 2, 3], &[2, 1], |_| false));
}

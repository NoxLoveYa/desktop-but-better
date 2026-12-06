use super::*;

const MS: i64 = 10_000;

fn window() -> Rect {
    Rect {
        left: 632,
        top: 268,
        right: 1128,
        bottom: 628,
    }
}

fn animation(kind: Kind) -> Animation {
    Animation {
        hwnd: 7,
        kind,
        t0: 1_000 * MS,
        rect: window(),
        dpi_scale: 1.0,
        under: Vec::new(),
        from: None,
        visible: None,
        button: None,
    }
}

#[test]
fn open_starts_small_and_transparent_and_ends_as_the_plain_window() {
    let a = animation(Kind::Open);
    let start = a.pose_at(a.t0);
    assert!((start.scale - 0.815).abs() < 1e-3 && start.opacity == 0.0);
    // The fade is over long before the scale (84 ms against 234 ms).
    let mid = a.pose_at(a.t0 + 100 * MS);
    assert!(mid.opacity > 0.99 && mid.scale < 0.99, "{mid:?}");
    let end = a.pose_at(a.t0 + 300 * MS);
    assert_eq!((end.scale, end.opacity), (1.0, 1.0));
    assert!(!a.is_over(a.t0 + 233 * MS) && a.is_over(a.t0 + 235 * MS));
}

#[test]
fn hide_and_close_fade_out_and_shrink_to_95_percent() {
    for kind in [Kind::Hide, Kind::Close] {
        let a = animation(kind);
        let start = a.pose_at(a.t0);
        assert_eq!((start.scale, start.opacity), (1.0, 1.0));
        let end = a.pose_at(a.t0 + 200 * MS);
        assert_eq!(end.opacity, 0.0);
        assert!((end.scale - 0.95).abs() < 1e-3);
        // The animation is over when the fade is (opacity 0 is a window that is gone), at
        // 148.5 ms, not at the end of a scale that has finished by 92 ms.
        assert!(a.end_ms() > 140.0 && a.end_ms() < 150.0, "{}", a.end_ms());
        assert!(a.kind.is_exit());
    }
    assert!(!Kind::Open.is_exit());
}

#[test]
fn a_late_start_joins_the_animation_part_way_through() {
    let a = animation(Kind::Open);
    let late = Animation {
        t0: a.t0 - 40 * MS,
        ..a.clone()
    };
    // 40 ms in: the same pose a window that started on time has 40 ms after its call.
    assert_eq!(late.pose_at(a.t0), a.pose_at(a.t0 + 40 * MS));
    // A call time in the future (clock ahead) holds the first pose.
    let early = Animation {
        t0: a.t0 + 5 * MS,
        ..a.clone()
    };
    assert_eq!(early.pose_at(a.t0), early.pose_at(early.t0));
}

#[test]
fn the_scale_is_about_a_point_that_stays_where_it_is() {
    let a = animation(Kind::Open);
    let anchor = a.anchor();
    // The window centre (880, 448) plus the measured offset (-63.8, -32.0).
    assert!(
        (anchor.0 - 816.2).abs() < 1e-3 && (anchor.1 - 416.0).abs() < 1e-3,
        "{anchor:?}"
    );
    let pose = Pose::scaled(0.8, anchor, 1.0);
    let r = pose.rect(window());
    // The anchor is the fixed point: a rectangle whose corner is the anchor keeps that corner.
    let corner = Rect {
        left: 816,
        top: 416,
        right: 900,
        bottom: 500,
    };
    let scaled = pose.rect(corner);
    assert_eq!((scaled.left, scaled.top), (816, 416));
    assert_eq!(scaled.width(), 67); // 84 * 0.8 = 67.2
                                    // The window shrinks to 0.8 of its size, towards the up-left anchor.
    assert!(
        (r.width() - 397).abs() <= 1 && (r.height() - 288).abs() <= 1,
        "{r:?}"
    );
    assert!(r.left > window().left && r.top > window().top);
}

#[test]
fn the_anchor_offset_scales_with_the_dpi() {
    let a = animation(Kind::Close);
    let at_150 = Animation {
        dpi_scale: 1.5,
        ..a.clone()
    };
    let (x1, y1) = a.anchor();
    let (x2, y2) = at_150.anchor();
    let centre = (880.0, 448.0);
    assert!(((x2 - centre.0) / (x1 - centre.0) - 1.5).abs() < 1e-4);
    assert!(((y2 - centre.1) / (y1 - centre.1) - 1.5).abs() < 1e-4);
}

#[test]
fn minimise_shrinks_about_the_button_and_ends_when_the_window_vanishes() {
    let button = (1390.0, 1392.0);
    let a = Animation {
        button: Some(button),
        ..animation(Kind::Minimize)
    };
    assert_eq!(a.anchor(), button);
    let start = a.pose_at(a.t0);
    assert_eq!((start.scale, start.opacity, start.frame), (1.0, 1.0, None));
    // No fade at any time, scale 0.056 at the end of its curve, gone at 172.2 ms (the vanishing frame).
    // (The curve is steep at its end: 0.2 at 170 ms, 0.056 at 174.2.)
    let late = a.pose_at(a.t0 + 170 * MS);
    assert!(late.scale < 0.25 && late.opacity == 1.0, "{late:?}");
    assert!((a.pose_at(a.t0 + 175 * MS).scale - 0.056).abs() < 1e-3);
    assert!((a.end_ms() - 172.2).abs() < 1e-3, "{}", a.end_ms());
    assert!(Kind::Minimize.is_exit() && !Kind::Restore.is_exit());
    // Without a known button the window's own centre is the anchor.
    assert_eq!(animation(Kind::Minimize).anchor(), (880.0, 448.0));
    // The thumbnail's rectangle shrinks towards the button, edges rounded like any scaled pose.
    let near_end = a.pose_at(a.t0 + 160 * MS);
    let r = near_end.rect(window());
    assert!(
        r.width() < window().width() / 2 && r.bottom > window().bottom,
        "{r:?}"
    );
}

#[test]
fn restore_is_hidden_until_the_window_appears_and_then_grows_from_the_button() {
    let a = Animation {
        button: Some((1390.0, 1392.0)),
        ..animation(Kind::Restore)
    };
    // The window first shows 12.6 ms after the call: before 7 ms (a tick ahead of it) nothing is drawn.
    assert_eq!(a.pose_at(a.t0 + 3 * MS).opacity, 0.0);
    let first = a.pose_at(a.t0 + 8 * MS);
    assert_eq!(first.opacity, 1.0);
    assert!((first.scale - 0.156).abs() < 0.01, "{first:?}");
    let end = a.pose_at(a.t0 + 190 * MS);
    assert_eq!((end.scale, end.opacity), (1.0, 1.0));
    assert!(!Kind::Restore.is_exit());
    assert!(a.end_ms() > 180.0 && a.end_ms() < 190.0, "{}", a.end_ms());
}

#[test]
fn a_morph_interpolates_the_visible_frame_on_its_table_and_crops_the_invisible_border() {
    let old = Rect {
        left: 640,
        top: 300,
        right: 1120,
        bottom: 620,
    };
    // The window rectangle after a maximise: the visible frame plus the 8 px border of a maximised window.
    let visible = Rect {
        left: 0,
        top: 0,
        right: 2560,
        bottom: 1392,
    };
    let rect = Rect {
        left: -8,
        top: -8,
        right: 2568,
        bottom: 1400,
    };
    let a = Animation {
        rect,
        from: Some(old),
        visible: Some(visible),
        ..animation(Kind::Maximize)
    };
    let frame = |ms: i64| {
        a.pose_at(a.t0 + ms * MS)
            .frame
            .expect("a morph pose has a frame")
    };
    // Nothing moves before the curve starts, the end is the visible frame.
    assert_eq!(frame(0), [640.0, 300.0, 1120.0, 620.0]);
    assert_eq!(frame(400), [0.0, 0.0, 2560.0, 1392.0]);
    // Half way in time (130 ms) the right edge is about half way (the curve is at 0.5 there), and the
    // edges move together.
    let mid = frame(130);
    assert!((mid[2] - (1120.0 + 0.5 * 1440.0)).abs() < 120.0, "{mid:?}");
    let progress = (mid[2] - 1120.0) / 1440.0;
    assert!((mid[0] - 640.0 * (1.0 - progress)).abs() < 1.0);
    // The table is what ends the animation (294 ms), not a Bezier's end.
    assert!(a.end_ms() > 290.0 && a.end_ms() < 300.0, "{}", a.end_ms());
    assert_eq!(a.pose_at(a.t0).crop, [8, 8, 8, 8]);
    assert!(
        Kind::Maximize.event() == Event::Maximize
            && Kind::RestoreDown.event() == Event::RestoreDown
    );
}

#[test]
fn each_kind_is_evaluated_a_little_ahead_of_or_behind_the_common_lead() {
    // 10 ms frames, so that the trims are easy to read: each kind is evaluated its trim of a frame
    // ahead of (or, negative, behind) the time the update shows at.
    let mut animator = Animator::new(10.0);
    for (kind, trim_frames) in [
        (Kind::Open, 0.0),
        (Kind::Hide, -0.1),
        (Kind::Close, -0.25),
        (Kind::Minimize, 0.5),
        (Kind::Restore, 0.6),
        (Kind::Maximize, 0.0),
        (Kind::RestoreDown, 0.0),
    ] {
        assert_eq!(kind.lead_trim_frames(), trim_frames, "{kind:?}");
        let a = Animation {
            hwnd: 7,
            ..animation(kind)
        };
        let at = a.t0 + 50 * MS;
        animator.start(a.clone());
        let shifted = at + (trim_frames * 10.0 * MS as f64).round() as i64;
        assert_eq!(
            animator.pose_of(7, at),
            Some(a.pose_at(shifted)),
            "{kind:?}"
        );
    }
    // The end of the animation is judged on the same shifted time: a close that ends at 148.5 ms is
    // not over when the update shows 150 ms after the call (2.5 ms behind: 147.5), is at 152.
    let close = Animation {
        hwnd: 7,
        ..animation(Kind::Close)
    };
    animator.start(close.clone());
    assert!(animator.expire(close.t0 + 150 * MS).is_empty());
    assert_eq!(animator.expire(close.t0 + 152 * MS).len(), 1);
    // Without a frame length there is no trim.
    let mut plain = Animator::default();
    let open = animation(Kind::Open);
    plain.start(open.clone());
    assert_eq!(
        plain.pose_of(7, open.t0 + 50 * MS),
        Some(open.pose_at(open.t0 + 50 * MS))
    );
}

#[test]
fn the_animator_keeps_one_animation_per_window_and_expires_the_finished_ones() {
    let mut animator = Animator::default();
    assert!(animator.is_empty());
    let open = animation(Kind::Open);
    let other = Animation {
        hwnd: 9,
        kind: Kind::Close,
        ..animation(Kind::Close)
    };
    animator.start(open.clone());
    animator.start(other);
    assert_eq!(animator.len(), 2);
    // A second animation of the same window replaces the first.
    animator.start(Animation {
        kind: Kind::Hide,
        ..open.clone()
    });
    assert_eq!(animator.len(), 2);
    assert!(animator.is_exiting(7) && animator.is_exiting(9));
    assert_eq!(animator.exiting().count(), 2);
    assert!(animator.pose_of(5, open.t0).is_none());
    assert!(animator.pose_of(7, open.t0).is_some());
    // Both are fades of 148.5 ms: nothing is over at 100 ms, both are at 200 ms.
    assert!(animator.expire(open.t0 + 100 * MS).is_empty());
    let over = animator.expire(open.t0 + 200 * MS);
    assert_eq!(over.len(), 2);
    assert!(animator.is_empty());
    animator.start(open.clone());
    assert!(animator.cancel(7).is_some() && animator.cancel(7).is_none());
    animator.start(open.clone());
    // A window that was hiding and is destroyed now closes: same start, the close curves.
    assert!(animator.retarget(7, Kind::Close) && !animator.retarget(8, Kind::Close));
    let closing = animator.get(7).unwrap();
    assert_eq!((closing.kind, closing.t0), (Kind::Close, open.t0));
    animator.clear();
    assert!(animator.is_empty());
}

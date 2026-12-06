use super::*;

fn window() -> Rect {
    Rect {
        left: 632,
        top: 268,
        right: 1128,
        bottom: 628,
    }
}

/// Where the window's edges land (`[left, right, top, bottom]`, screen pixels) when a thumbnail with
/// this `(source, destination)` is drawn: the mapping DWM applies, source span onto destination span.
fn landed(window: Rect, source: Rect, dest: Rect) -> [f32; 4] {
    let at = |p: i32, s: (i32, i32), d: (i32, i32)| {
        d.0 as f32 + (p - s.0) as f32 * (d.1 - d.0) as f32 / (s.1 - s.0) as f32
    };
    let (sx, dx) = ((source.left, source.right), (dest.left, dest.right));
    let (sy, dy) = ((source.top, source.bottom), (dest.top, dest.bottom));
    [
        at(0, sx, dx),
        at(window.width(), sx, dx),
        at(0, sy, dy),
        at(window.height(), sy, dy),
    ]
}

#[test]
fn the_fitted_layout_puts_the_window_edges_within_a_fraction_of_a_pixel() {
    let margin = Margin {
        left: 48,
        top: 40,
        right: 48,
        bottom: 88,
    };
    let win = window();
    let grown = margin.grow(win);
    let (mut fit_total, mut naive_total, mut fit_worst) = (0.0f32, 0.0f32, 0.0f32);
    let (mut fit_worst_below, mut count) = (0.0f32, 0.0);
    for i in 0..400 {
        let scale = 0.8 + 0.0005 * i as f32;
        let pose = Pose::scaled(
            scale,
            (816.2 + 0.01 * i as f32, 416.0 - 0.013 * i as f32),
            1.0,
        );
        let exact = |v: i32, a: f32| a + scale * (v as f32 - a);
        let want = [
            exact(win.left, pose.anchor.0),
            exact(win.right, pose.anchor.0),
            exact(win.top, pose.anchor.1),
            exact(win.bottom, pose.anchor.1),
        ];
        let (source, dest) = pose.fit(win, margin);
        // The source stays about the window grown by the margin (the shadow is still all in it).
        assert!(
            (source.left + margin.left).abs() <= SOURCE_SLACK
                && (source.top + margin.top).abs() <= SOURCE_SLACK
        );
        // The far end moves with the start and with the length: twice the slack at most. Inwards, that
        // leaves the margin 4 px short of the bottom shadow's reach (88 - 20 = 68 against 72 px, where
        // the shadow is under 1 level); the left, top and right margins keep theirs.
        assert!((source.right - (win.width() + margin.right)).abs() <= 2 * SOURCE_SLACK);
        assert!((source.bottom - (win.height() + margin.bottom)).abs() <= 2 * SOURCE_SLACK);
        let fit = landed(win, source, dest);
        // The same window with the nominal source and the destination rounded, for comparison.
        let naive = landed(
            win,
            Rect {
                left: -margin.left,
                top: -margin.top,
                right: win.width() + margin.right,
                bottom: win.height() + margin.bottom,
            },
            pose.rect(grown),
        );
        for k in 0..4 {
            fit_total += (fit[k] - want[k]).abs();
            naive_total += (naive[k] - want[k]).abs();
            fit_worst = fit_worst.max((fit[k] - want[k]).abs());
            if scale <= 0.97 {
                fit_worst_below = fit_worst_below.max((fit[k] - want[k]).abs());
            }
            count += 1.0;
        }
    }
    // Below 97 % (where the sources can be moved by a fraction of a pixel per pixel moved) the edges land
    // within 0.2 px; closer to 100 % the steps are too coarse to help, and half a pixel is the bound.
    assert!(
        fit_worst_below <= 0.2,
        "worst below 97 %: {fit_worst_below}"
    );
    // Rounding the far edges alone is off by a quarter pixel on average, half a pixel at worst; the
    // fit is an order of magnitude closer.
    assert!(naive_total / count > 0.15, "{}", naive_total / count);
    assert!(fit_total / count < 0.1, "mean {}", fit_total / count);
    assert!(fit_worst <= 0.6, "worst {fit_worst}");
    // An identity pose needs no fitting: the plain layout is exact.
    let identity = Pose::scaled(1.0, (816.2, 416.0), 1.0);
    let (source, dest) = identity.fit(win, margin);
    assert_eq!(dest, grown);
    assert_eq!(
        source,
        Rect {
            left: -48,
            top: -40,
            right: win.width() + 48,
            bottom: win.height() + 88
        }
    );
}

#[test]
fn a_morph_lays_the_whole_window_out_without_its_shadow() {
    let window = Rect {
        left: -8,
        top: -8,
        right: 2568,
        bottom: 1400,
    };
    let margin = Margin {
        left: 48,
        top: 40,
        right: 48,
        bottom: 88,
    };
    // Half way from a small window to the maximised one: the visible frame at (200, 100)-(1400, 900).
    let pose = Pose {
        scale: 1.0,
        anchor: (0.0, 0.0),
        opacity: 1.0,
        frame: Some([200.0, 100.0, 1400.0, 900.0]),
        crop: [8, 8, 8, 8],
    };
    let (source, dest) = pose.fit(window, margin);
    // The source is the visible frame (the 8 px border is cut), a little longer or moved by the fit's
    // slack, and holds all of it; no shadow margin is added.
    assert!(
        source.left >= 8 - SOURCE_SLACK && source.left <= 8 + SOURCE_SLACK,
        "{source:?}"
    );
    assert!(
        source.right >= window.width() - 8 && source.right <= window.width() - 8 + 2 * SOURCE_SLACK,
        "{source:?}"
    );
    // Both edges land within a pixel of the frame: the destination maps the source span to the frame.
    let landed = |p: i32, s: (i32, i32), d: (i32, i32)| {
        d.0 as f32 + (p - s.0) as f32 * (d.1 - d.0) as f32 / (s.1 - s.0) as f32
    };
    let (lx, rx) = (
        landed(8, (source.left, source.right), (dest.left, dest.right)),
        landed(
            window.width() - 8,
            (source.left, source.right),
            (dest.left, dest.right),
        ),
    );
    assert!(
        (lx - 200.0).abs() < 1.0 && (rx - 1400.0).abs() < 1.0,
        "{lx} {rx}"
    );
}

#[test]
fn the_identity_pose_is_the_window() {
    let p = Pose::scaled(1.0, (816.2, 416.0), 1.0);
    assert_eq!(p.rect(window()), window());
}

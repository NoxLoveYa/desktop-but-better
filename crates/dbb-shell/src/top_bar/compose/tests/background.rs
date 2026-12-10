//! Tests of the background strip.

use super::*;

#[test]
fn the_background_strip_is_the_whole_window_edge_to_edge_and_square() {
    let p = background(true, 1920, 37).expect("a piece while the background is on");
    assert_eq!(
        p.rect,
        Rect {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 37
        }
    );
    assert_eq!(p.radius, 0);
    assert!(
        background(false, 1920, 37).is_none(),
        "no piece while it is off: no glass, no source"
    );
    for (w, h) in [(2560, 28), (1920, 37), (3840, 56)] {
        let p = background(true, w, h).unwrap();
        assert_eq!(
            (
                p.rect.left,
                p.rect.top,
                p.rect.width(),
                p.rect.height(),
                p.radius
            ),
            (0, 0, w, h, 0)
        );
    }
}

#[test]
fn the_strip_has_one_hairline_along_its_bottom_edge_only() {
    assert_eq!(
        strip_line(1920, 37),
        Rect {
            left: 0,
            top: 36,
            right: 1920,
            bottom: 37
        }
    );
    // One physical pixel at every scale: a 200 % bar (56 px) has the same hairline.
    assert_eq!(
        strip_line(2560, 56),
        Rect {
            left: 0,
            top: 55,
            right: 2560,
            bottom: 56
        }
    );
    for strip_h in [1, 24, 37, 111] {
        let l = strip_line(1920, strip_h);
        assert!(
            l.bottom == strip_h && l.left == 0 && l.right == 1920 && l.height() == 1,
            "strip {strip_h}: {l:?}"
        );
    }
    assert_eq!(strip_line(1920, 0).height(), 0, "no bar, no line");
}

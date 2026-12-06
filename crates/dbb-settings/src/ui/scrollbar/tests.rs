use super::*;

fn column() -> Rect {
    Rect::from_min_max(pos2(100.0, 40.0), pos2(106.0, 440.0))
}

#[test]
fn the_thumb_follows_the_offset_and_is_absent_when_the_content_fits() {
    let t = column();
    assert!(thumb_rect(t, 400.0, 400.0, 0.0).is_none());
    assert!(thumb_rect(t, 0.0, 800.0, 0.0).is_none());
    let top = thumb_rect(t, 400.0, 800.0, 0.0).unwrap();
    assert_eq!((top.top(), top.height()), (40.0, 200.0));
    let bottom = thumb_rect(t, 400.0, 800.0, 400.0).unwrap();
    assert_eq!(bottom.bottom(), 440.0);
    // A very long page keeps a thumb one can grab; an offset past the end stays in the track.
    let long = thumb_rect(t, 400.0, 100_000.0, 1e9).unwrap();
    assert_eq!(long.height(), MIN_THUMB);
    assert_eq!(long.bottom(), 440.0);
}

#[test]
fn dragging_maps_the_thumb_back_to_an_offset() {
    let t = column();
    let thumb = thumb_rect(t, 400.0, 800.0, 100.0).unwrap();
    let back = offset_at(t, thumb.height(), 400.0, thumb.top());
    assert!((back - 100.0).abs() < 0.01, "{back}");
    assert_eq!(offset_at(t, 200.0, 400.0, -50.0), 0.0);
    assert_eq!(offset_at(t, 200.0, 400.0, 900.0), 400.0);
    assert_eq!(offset_at(t, 400.0, 400.0, 50.0), 0.0);
}

#[test]
fn the_thumb_holds_then_fades_to_nothing() {
    assert_eq!(opacity(10.0, 10.0), 1.0);
    assert_eq!(opacity(10.0 + HOLD, 10.0), 1.0);
    let mid = opacity(10.0 + HOLD + FADE / 2.0, 10.0);
    assert!(mid > 0.4 && mid < 0.6, "{mid}");
    assert_eq!(opacity(10.0 + HOLD + FADE, 10.0), 0.0);
    assert_eq!(opacity(99.0, 10.0), 0.0);
}

#[test]
fn the_track_sits_in_the_gutter_beside_the_cards() {
    let full = Rect::from_min_size(pos2(24.0, 24.0), vec2(880.0, 640.0));
    let t = track(full, 40.0);
    assert_eq!(full.right() - t.right(), EDGE);
    assert_eq!(t.width(), BAR_W);
    assert!(t.top() >= full.top() + 40.0 && t.bottom() < full.bottom());
    let near = near_strip(full, t);
    assert!(near.contains(t.center()));
}

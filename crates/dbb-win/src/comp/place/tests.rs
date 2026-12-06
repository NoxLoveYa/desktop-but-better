use super::*;

const fn r(x: f32, y: f32, w: f32, h: f32) -> RectF {
    RectF { x, y, w, h }
}

#[test]
fn resize_moves_the_sprite_and_clips_at_its_origin() {
    let p = place(
        RectMode::Resize,
        r(0.0, 0.0, 700.0, 100.0),
        r(20.5, 10.0, 460.0, 79.0),
        28.0,
    );
    assert_eq!(p.sprite_offset, [20.5, 10.0]);
    assert_eq!(p.sprite_size, [460.0, 79.0]);
    assert_eq!(p.clip_offset, [0.0, 0.0]);
    assert_eq!(p.clip_size, [460.0, 79.0]);
    assert_eq!(p.radius, 28.0);
}

#[test]
fn clip_only_keeps_the_sprite_and_offsets_the_clip_relative_to_it() {
    let bounds = r(10.0, 5.0, 700.0, 100.0);
    let a = place(
        RectMode::ClipOnly,
        bounds,
        r(130.0, 10.0, 460.0, 79.0),
        20.0,
    );
    let b = place(RectMode::ClipOnly, bounds, r(60.0, 10.0, 600.0, 79.0), 20.0);
    for p in [a, b] {
        assert_eq!(p.sprite_offset, [10.0, 5.0]);
        assert_eq!(p.sprite_size, [700.0, 100.0]);
    }
    assert_eq!(a.clip_offset, [120.0, 5.0]);
    assert_eq!(a.clip_size, [460.0, 79.0]);
    assert_eq!(b.clip_offset, [50.0, 5.0]);
    assert_eq!(b.clip_size, [600.0, 79.0]);
}

#[test]
fn radius_is_at_most_half_the_shorter_side_and_never_negative() {
    assert_eq!(clamp_radius(50.0, 460.0, 79.0), 39.5);
    assert_eq!(clamp_radius(-3.0, 460.0, 79.0), 0.0);
    assert_eq!(clamp_radius(f32::NAN, 460.0, 79.0), 0.0);
    assert_eq!(clamp_radius(10.0, 0.0, 79.0), 0.0);
    let p = place(
        RectMode::Resize,
        r(0.0, 0.0, 10.0, 10.0),
        r(0.0, 0.0, 40.0, 20.0),
        99.0,
    );
    assert_eq!(p.radius, 10.0);
}

#[test]
fn broken_rects_become_empty_not_nan() {
    let p = place(
        RectMode::Resize,
        r(0.0, 0.0, 1.0, 1.0),
        r(f32::NAN, 3.0, -5.0, f32::INFINITY),
        4.0,
    );
    assert_eq!(p.sprite_offset, [0.0, 3.0]);
    assert_eq!(p.sprite_size, [0.0, 0.0]);
    assert_eq!(p.radius, 0.0);
    let p = place(
        RectMode::ClipOnly,
        r(f32::NAN, 0.0, 9.0, 9.0),
        r(1.0, 1.0, 2.0, 2.0),
        0.0,
    );
    assert_eq!(p.sprite_offset, [0.0, 0.0]);
    assert_eq!(p.clip_offset, [1.0, 1.0]);
}

use super::*;

const PITCH: f32 = 56.0;

fn curve() -> Magnify {
    Magnify::new(DEFAULT_MAGNIFICATION, PITCH)
}

#[test]
fn the_icon_under_the_cursor_grows_most_by_the_setting() {
    let m = curve();
    assert!((m.scale(0.0) - 1.6).abs() < 1e-6);
    assert!(m.scale(0.0) > m.scale(1.0));
    assert!(m.scale(PITCH) > 1.0 && m.scale(PITCH) < m.scale(0.0));
}

#[test]
fn the_profile_is_symmetric() {
    let m = curve();
    for i in 0..=300 {
        let d = i as f32;
        assert_eq!(m.scale(d), m.scale(-d));
    }
    // Around a cursor between two icons that are symmetric about it.
    let centres = [100.0, 200.0, 300.0, 400.0];
    let mut out = [0.0; 4];
    m.fill(250.0, &centres, &mut out);
    assert!((out[1] - out[2]).abs() < 1e-6);
    assert!((out[0] - out[3]).abs() < 1e-6);
    assert!(out[1] > out[0]);
}

#[test]
fn the_scale_falls_with_the_distance_and_ends_at_1() {
    let m = curve();
    let mut last = f32::MAX;
    for i in 0..=400 {
        let s = m.scale(i as f32);
        assert!(s <= last + 1e-6, "monotonic at {i}");
        assert!((1.0..=1.6 + 1e-6).contains(&s));
        last = s;
    }
    assert_eq!(m.scale(m.radius), 1.0);
    assert_eq!(m.scale(m.radius * 3.0), 1.0);
    assert_eq!(m.scale(f32::INFINITY), 1.0);
}

#[test]
fn the_amount_follows_the_setting_inside_its_range() {
    assert!((Magnify::new(1.3, PITCH).scale(0.0) - 1.3).abs() < 1e-6);
    assert!((Magnify::new(2.0, PITCH).scale(0.0) - 2.0).abs() < 1e-6);
    // Out of range, or not a number: clamped, never below the lowest.
    assert!((Magnify::new(9.5, PITCH).scale(0.0) - 2.0).abs() < 1e-6);
    assert!((Magnify::new(0.2, PITCH).scale(0.0) - 1.1).abs() < 1e-6);
    assert!((Magnify::new(f32::NAN, PITCH).scale(0.0) - 1.6).abs() < 1e-6);
}

#[test]
fn the_cursor_between_two_icons_picks_the_nearer() {
    let m = curve();
    let centres = [0.0, PITCH, 2.0 * PITCH];
    let mut out = [0.0; 3];
    m.fill(PITCH * 0.9, &centres, &mut out);
    assert!(out[1] > out[0] && out[1] > out[2]);
    // The cursor is 0.9 pitch from the first icon and 1.1 from the third.
    assert!(out[0] > out[2]);
}

#[test]
fn the_spread_sets_the_radius_in_pitches_and_2_5_is_today() {
    let today = Magnify::new(DEFAULT_MAGNIFICATION, PITCH);
    let same = Magnify::with_spread(DEFAULT_MAGNIFICATION, PITCH, 2.5);
    assert_eq!(today, same);
    assert_eq!(today.radius, PITCH * INFLUENCE_PITCHES);
    for d in [0.0, 10.0, 56.0, 100.0, 139.0, 140.0, 500.0] {
        assert_eq!(today.scale(d), same.scale(d), "distance {d}");
    }
    let wide = Magnify::with_spread(1.6, PITCH, 4.0);
    let narrow = Magnify::with_spread(1.6, PITCH, 1.5);
    assert_eq!((wide.radius, narrow.radius), (4.0 * PITCH, 1.5 * PITCH));
    // Two pitches away: the wide curve still lifts the icon, the narrow one is done.
    assert!(wide.scale(2.0 * PITCH) > 1.0);
    assert_eq!(narrow.scale(2.0 * PITCH), 1.0);
    // Out of range or not a number: clamped, or today's.
    assert_eq!(Magnify::with_spread(1.6, PITCH, 9.0).radius, 4.0 * PITCH);
    assert_eq!(Magnify::with_spread(1.6, PITCH, 0.1).radius, 1.5 * PITCH);
    assert_eq!(Magnify::with_spread(1.6, PITCH, f32::NAN), today);
}

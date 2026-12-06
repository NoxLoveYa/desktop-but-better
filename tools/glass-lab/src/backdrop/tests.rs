use super::*;

fn px(b: &Backdrop, x: u32, y: u32) -> [u8; 3] {
    let i = ((y * b.w + x) * 4) as usize;
    [b.rgba[i], b.rgba[i + 1], b.rgba[i + 2]]
}

fn luma(c: [u8; 3]) -> f32 {
    0.2126 * f32::from(c[0]) + 0.7152 * f32::from(c[1]) + 0.0722 * f32::from(c[2])
}

#[test]
fn flat_cards_have_the_documented_luma() {
    let (dark, light) = (flat_dark(), flat_light());
    assert_eq!(px(&dark, 5, 5), [28, 30, 36]);
    assert!((luma(px(&dark, 5, 5)) - 31.0).abs() < 1.5);
    assert_eq!(px(&light, 900, 900), [228, 230, 232]);
    assert!((luma(px(&light, 5, 5)) - 230.0).abs() < 1.5);
    assert_eq!(
        (dark.w, dark.h, dark.rgba.len()),
        (1920, 1080, 1920 * 1080 * 4)
    );
}

#[test]
fn night_is_a_dark_gradient_with_stars_and_streaks() {
    let b = night();
    assert_eq!((b.w, b.h, b.rgba.len()), (1920, 1080, 1920 * 1080 * 4));
    // Corner far from the blob, the streaks and (almost surely) every star: the gradient ends.
    assert_eq!(px(&b, 0, 0), [10, 12, 24]);
    let bottom = px(&b, 0, 1079);
    assert!(bottom[0] >= 40 && bottom[0] < 48, "{bottom:?}");
    // The blob adds violet: brighter than the plain gradient at its centre.
    let at_blob = px(&b, 1240, 360);
    assert!(at_blob[0] > 40 && at_blob[2] > 70, "{at_blob:?}");
    // The streaks cross the glass position (960, 540): lit centre, dark 6 px away.
    assert!(luma(px(&b, 960, 540)) > luma(px(&b, 960, 548)) + 40.0);
    // Stars: pixels of value 180 or more are rare but present.
    let stars = b
        .rgba
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|p| p[0] >= 180 && p[0] == p[1] && p[1] == p[2])
        .count();
    assert!((400..=2400).contains(&stars), "{stars}");
}

#[test]
fn backdrops_are_deterministic() {
    assert!(night().rgba == night().rgba);
    assert!(daylight().rgba == daylight().rgba);
}

#[test]
fn daylight_has_sky_horizon_sand_and_driftwood() {
    let b = daylight();
    assert_eq!(px(&b, 100, 0), [110, 165, 225]);
    let sky = px(&b, 100, 530);
    assert!(sky[0] > 220 && sky[2] > 240, "{sky:?}");
    // Horizon line at y = h / 2.
    assert_eq!(px(&b, 100, 540), [188, 197, 208]);
    // Sand: within +-8 of the base colour, away from the driftwood.
    for x in (0..700).step_by(7) {
        let c = px(&b, x, 900);
        for (v, base) in c.into_iter().zip([226i32, 212, 182]) {
            assert!((i32::from(v) - base).abs() <= 8, "{x}: {c:?}");
        }
    }
    // Driftwood lies under the glass: a dark pixel on its first piece.
    let (x, y) = (910, 600);
    assert_eq!(px(&b, x, y), [92, 70, 52]);
}

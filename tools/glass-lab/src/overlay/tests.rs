use super::*;

const SHAPE: Shape = Shape {
    half_w: 200.0,
    half_h: 80.0,
    radius: 60.0,
};

#[test]
fn regions_of_the_dock_shape() {
    // Offsets from the centre: left side, top edge, top-left arc, deep inside, outside.
    assert_eq!(classify(&SHAPE, -195.5, 0.0), Region::Sides);
    assert_eq!(classify(&SHAPE, 0.0, -75.5), Region::Hairlines);
    assert_eq!(classify(&SHAPE, -165.5, -55.5), Region::Corners);
    assert_eq!(classify(&SHAPE, 0.0, 0.0), Region::Deep);
    assert_eq!(classify(&SHAPE, 0.0, -85.0), Region::Outside);
    // The silhouette pixel is the edge ring, not a side.
    assert_eq!(classify(&SHAPE, -199.8, 0.0), Region::Edge);
}

#[test]
fn body_of_a_grey_backdrop_matches_the_doc_numbers() {
    let params = GlassParams::default();
    // Light scheme at appearance 0.5: grey 0.35 gives about 0.46, and the inverse finds it.
    let b0 = luma(body_of(&params, 0.35));
    assert!((b0 - params.resolve().overlay_body).abs() < 1e-4);
    let g = grey_for_body(&params, b0).unwrap();
    assert!((g - 0.35).abs() < 1e-3, "{g}");
    // A body darker than the veil's floor does not exist.
    assert!(grey_for_body(&params, 0.01).is_none());
}

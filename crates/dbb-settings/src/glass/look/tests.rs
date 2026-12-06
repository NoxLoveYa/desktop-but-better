use super::*;

#[test]
fn the_look_follows_the_glass_keys_and_the_scheme_but_not_opacity() {
    let glass = dbb_config::Glass {
        appearance: 0.8,
        opacity: 0.1,
        edge_dark: 0.3,
        blur: 1.5,
        refraction: 0.5,
        ..dbb_config::Settings::default().glass
    };
    let dark = Look::of(&glass, true);
    let light = Look::of(&glass, false);
    assert!(!dark.light && light.light);
    let p = light.base([400.0, 200.0], 18.0, 144);
    assert_eq!(p.appearance, 0.8);
    assert_eq!(p.edge_dark, 0.3);
    assert_eq!(p.scheme, 1.0);
    assert_eq!(dark.base([400.0, 200.0], 18.0, 144).scheme, 0.0);
    assert_eq!(
        p.opacity, 1.0,
        "a window at opacity 0 could not be used to put it back"
    );
    assert_eq!(p.size_px, [400.0, 200.0]);
    assert_eq!(p.corner_radius_px, 18.0);
}

#[test]
fn the_sprite_is_made_from_the_same_parameters_as_the_overlay() {
    let look = Look::of(&dbb_config::Settings::default().glass, true);
    let (size, radius, dpi) = ([1320.0, 960.0], 21.0, 144);
    let from_params = GlassLook::from_params(&look.base(size, radius, dpi));
    assert_eq!(look.sprite(size, radius, dpi), from_params);
    let frosted = Look {
        appearance: 1.0,
        ..look
    };
    assert_ne!(
        frosted.sprite(size, radius, dpi),
        from_params,
        "appearance reaches the blur"
    );
}

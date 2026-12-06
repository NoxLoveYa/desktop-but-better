use super::*;

fn look(scheme: f32, paint: Paint) -> Look {
    Look {
        scheme,
        paint,
        ..Look::default()
    }
}

#[test]
fn dark_wallpaper_gets_light_text_and_light_wallpaper_dark_text() {
    assert_eq!(choose(0.1, None), Ink::Light);
    assert_eq!(choose(0.9, None), Ink::Dark);
    assert_eq!(choose(0.50, None), Ink::Dark);
    assert_eq!(choose(0.49, None), Ink::Light);
}

#[test]
fn the_ink_in_use_stays_inside_the_band() {
    // Around the middle a slideshow of near-equal pictures does not flip the text.
    for luma in [0.45, 0.50, 0.55] {
        assert_eq!(choose(luma, Some(Ink::Dark)), Ink::Dark, "{luma}");
        assert_eq!(choose(luma, Some(Ink::Light)), Ink::Light, "{luma}");
    }
    // Outside the band it follows.
    assert_eq!(choose(0.40, Some(Ink::Dark)), Ink::Light);
    assert_eq!(choose(0.60, Some(Ink::Light)), Ink::Dark);
}

#[test]
fn the_wallpaper_beats_the_theme_and_the_theme_covers_for_a_wallpaper_that_cannot_be_read() {
    let light_theme = look(1.0, Paint::Glass);
    let dark_theme = look(0.0, Paint::Glass);
    assert_eq!(resolve(&light_theme, Some(Ink::Light), false), Ink::Light);
    assert_eq!(resolve(&dark_theme, Some(Ink::Dark), false), Ink::Dark);
    assert_eq!(resolve(&light_theme, None, false), Ink::Dark);
    assert_eq!(resolve(&dark_theme, None, false), Ink::Light);
}

#[test]
fn a_glass_background_takes_the_glass_scheme_not_the_wallpaper() {
    // Light glass over a dark wallpaper: dark text; dark glass over a light wallpaper: light text.
    assert_eq!(
        resolve(&look(1.0, Paint::Glass), Some(Ink::Light), true),
        Ink::Dark
    );
    assert_eq!(
        resolve(&look(0.0, Paint::Glass), Some(Ink::Dark), true),
        Ink::Light
    );
    // In refraction `scheme` holds the value the backdrop's luma chose (a cross-fade crosses 0.5).
    assert_eq!(resolve(&look(0.49, Paint::Glass), None, true), Ink::Light);
    assert_eq!(resolve(&look(0.5, Paint::Glass), None, true), Ink::Dark);
    // The tint of "transparency off" is a scheme too; high contrast still follows its window colour.
    assert_eq!(
        resolve(&look(1.0, Paint::Tint), Some(Ink::Light), true),
        Ink::Dark
    );
    assert_eq!(
        resolve(
            &look(0.0, Paint::HighContrast([1.0; 3])),
            Some(Ink::Light),
            true
        ),
        Ink::Dark
    );
}

#[test]
fn a_faint_glass_background_leaves_the_text_to_the_wallpaper() {
    let faint = |scheme: f32, opacity: f32, paint: Paint| Look {
        scheme,
        opacity,
        paint,
        ..Look::default()
    };
    // Below the threshold the wallpaper decides, even though the glass scheme says otherwise.
    assert_eq!(
        resolve(&faint(1.0, 0.49, Paint::Glass), Some(Ink::Light), true),
        Ink::Light
    );
    assert_eq!(
        resolve(&faint(0.0, 0.1, Paint::Glass), Some(Ink::Dark), true),
        Ink::Dark
    );
    // Without a readable wallpaper the theme covers.
    assert_eq!(
        resolve(&faint(1.0, 0.1, Paint::Glass), None, true),
        Ink::Dark
    );
    // At the threshold the glass takes over.
    assert_eq!(
        resolve(
            &faint(1.0, GLASS_INK_OPACITY, Paint::Glass),
            Some(Ink::Light),
            true
        ),
        Ink::Dark
    );
    // The tint is opaque whatever `opacity` says; high contrast ignores both.
    assert_eq!(
        resolve(&faint(1.0, 0.0, Paint::Tint), Some(Ink::Light), true),
        Ink::Dark
    );
    assert_eq!(
        resolve(
            &faint(0.0, 0.0, Paint::HighContrast([1.0; 3])),
            Some(Ink::Light),
            true
        ),
        Ink::Dark
    );
}

#[test]
fn high_contrast_follows_the_window_colour_not_the_wallpaper() {
    assert_eq!(
        resolve(
            &look(0.0, Paint::HighContrast([1.0, 1.0, 1.0])),
            Some(Ink::Light),
            false
        ),
        Ink::Dark
    );
    assert_eq!(
        resolve(
            &look(1.0, Paint::HighContrast([0.0, 0.0, 0.0])),
            Some(Ink::Dark),
            false
        ),
        Ink::Light
    );
    assert_eq!(
        shadow_rgba(&look(0.0, Paint::HighContrast([0.0; 3])), Ink::Light)[3],
        0.0
    );
}

#[test]
fn text_and_shadow_are_opposites() {
    assert_eq!(text_rgb(Ink::Light), LIGHT_TEXT);
    assert_eq!(text_rgb(Ink::Dark), DARK_TEXT);
    let l = look(0.0, Paint::Glass);
    assert!(shadow_rgba(&l, Ink::Light)[0] < 0.1 && shadow_rgba(&l, Ink::Dark)[0] > 0.9);
    assert!(shadow_rgba(&l, Ink::Light)[3] > 0.0 && shadow_rgba(&l, Ink::Dark)[3] > 0.0);
}

#[test]
fn the_strip_outline_is_light_on_dark_glass_dark_on_light_and_fades_with_the_glass() {
    let glass = |opacity: f32| Look {
        opacity,
        ..look(0.5, Paint::Glass)
    };
    let hc = [0.9, 0.8, 0.1];
    let (light, dark) = (
        strip_line_rgba(&glass(1.0), Ink::Light, hc),
        strip_line_rgba(&glass(1.0), Ink::Dark, hc),
    );
    assert_eq!(light[..3], [1.0, 1.0, 1.0]);
    assert_eq!(dark[..3], [0.0, 0.0, 0.0]);
    assert!(
        light[3] > 0.0 && dark[3] > 0.0 && light[3] < 0.5 && dark[3] < 0.5,
        "a hairline, not a bar"
    );
    assert!((strip_line_rgba(&glass(0.5), Ink::Light, hc)[3] - light[3] * 0.5).abs() < 1e-6);
    // Opaque tint: not faded.
    assert_eq!(
        strip_line_rgba(&look(1.0, Paint::Tint), Ink::Dark, hc)[3],
        dark[3]
    );
    // High contrast: a solid line in the theme's text colour, whatever the ink and the opacity say.
    for ink in [Ink::Light, Ink::Dark] {
        let l = strip_line_rgba(
            &Look {
                opacity: 0.1,
                ..look(1.0, Paint::HighContrast([1.0; 3]))
            },
            ink,
            hc,
        );
        assert_eq!(l, [0.9, 0.8, 0.1, 1.0], "{ink:?}");
    }
}

#[test]
fn highlights_put_the_accent_under_the_item_and_off_leaves_the_veil() {
    for ink in [Ink::Light, Ink::Dark] {
        for pressed in [false, true] {
            assert_eq!(
                plate_rgba_with(ink, pressed, None),
                plate_rgba(ink, pressed),
                "{ink:?}"
            );
        }
        // The same accent under either ink: hover 0.30, pressed 0.48.
        let accent = Some([0.2, 0.4, 1.0]);
        assert_eq!(plate_rgba_with(ink, false, accent), [0.2, 0.4, 1.0, 0.30]);
        assert_eq!(plate_rgba_with(ink, true, accent), [0.2, 0.4, 1.0, 0.48]);
    }
}

#[test]
fn a_pressed_plate_is_stronger_than_a_hovered_one() {
    for ink in [Ink::Light, Ink::Dark] {
        let (hover, down) = (plate_rgba(ink, false), plate_rgba(ink, true));
        assert!(
            down[3] > hover[3] && hover[3] > 0.0 && down[3] < 0.5,
            "{ink:?}"
        );
    }
}

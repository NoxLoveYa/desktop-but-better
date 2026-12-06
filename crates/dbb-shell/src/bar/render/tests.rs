use super::*;
use crate::bar::Rect;

fn glass(scheme: Scheme) -> Glass {
    Glass {
        scheme,
        ..Glass::default()
    }
}

#[test]
fn auto_follows_the_windows_theme_and_the_overrides_do_not() {
    assert_eq!(scheme_value(Scheme::Auto, true), 0.0);
    assert_eq!(scheme_value(Scheme::Auto, false), 1.0);
    assert_eq!(scheme_value(Scheme::Light, true), 1.0);
    assert_eq!(scheme_value(Scheme::Dark, false), 0.0);
}

#[test]
fn the_look_carries_the_settings() {
    let g = Glass {
        appearance: 0.25,
        opacity: 0.8,
        edge_dark: 0.3,
        ..glass(Scheme::Dark)
    };
    let l = look(&g, &Env::default());
    assert_eq!(
        (l.appearance, l.opacity, l.edge_dark, l.scheme, l.paint),
        (0.25, 0.8, 0.3, 0.0, Paint::Glass)
    );
}

#[test]
fn the_look_carries_blur_and_refraction_and_their_defaults_are_today() {
    let d = look(&Glass::default(), &Env::default());
    assert_eq!((d.blur, d.refraction), (1.0, 1.0));
    let g = Glass {
        blur: 0.5,
        refraction: 2.0,
        ..Glass::default()
    };
    let l = look(&g, &Env::default());
    assert_eq!((l.blur, l.refraction), (0.5, 2.0));
    // High contrast and transparency off still carry them (the base parameters ignore what they do not draw).
    let hc = Env {
        high_contrast: Some([0.0; 3]),
        ..Env::default()
    };
    assert_eq!((look(&g, &hc).blur, look(&g, &hc).refraction), (0.5, 2.0));
}

#[test]
fn only_the_auto_scheme_follows_the_backdrop_in_refraction() {
    let env = Env::default();
    assert!(look(&glass(Scheme::Auto), &env).scheme_auto);
    assert!(!look(&glass(Scheme::Light), &env).scheme_auto);
    assert!(!look(&glass(Scheme::Dark), &env).scheme_auto);
}

#[test]
fn refraction_needs_transparency_no_high_contrast_and_no_energy_saver() {
    assert!(Env::default().refraction_ok());
    assert!(!Env {
        advanced_effects: false,
        ..Env::default()
    }
    .refraction_ok());
    assert!(!Env {
        high_contrast: Some([0.0; 3]),
        ..Env::default()
    }
    .refraction_ok());
    assert!(!Env {
        energy_saver: true,
        ..Env::default()
    }
    .refraction_ok());
    // Option B does not change with energy saver: only the transparency and high contrast pick its paint.
    assert_eq!(
        look(
            &glass(Scheme::Auto),
            &Env {
                energy_saver: true,
                ..Env::default()
            }
        )
        .paint,
        Paint::Glass
    );
}

#[test]
fn transparency_off_is_a_tint_and_high_contrast_beats_it() {
    let g = glass(Scheme::Auto);
    let off = Env {
        advanced_effects: false,
        ..Env::default()
    };
    assert_eq!(look(&g, &off).paint, Paint::Tint);
    let hc = Env {
        high_contrast: Some([1.0, 1.0, 1.0]),
        ..off
    };
    assert_eq!(look(&g, &hc).paint, Paint::HighContrast([1.0, 1.0, 1.0]));
    assert_eq!(
        look(
            &g,
            &Env {
                high_contrast: Some([0.0; 3]),
                ..Env::default()
            }
        )
        .paint,
        Paint::HighContrast([0.0; 3])
    );
}

#[test]
fn the_top_bar_opacity_is_a_percent_of_the_glass_opacity() {
    let l = look(
        &Glass {
            opacity: 0.8,
            ..glass(Scheme::Dark)
        },
        &Env::default(),
    );
    assert_eq!(top_bar_look(l, 100), l, "100 % is the dock's look");
    assert!((top_bar_look(l, 50).opacity - 0.4).abs() < 1e-6);
    assert_eq!(top_bar_look(l, 0).opacity, 0.0);
    assert_eq!(top_bar_look(l, 500), l, "a value past 100 counts as 100");
    let faded = top_bar_look(l, 25);
    assert_eq!(
        (
            faded.scheme,
            faded.appearance,
            faded.paint,
            faded.scheme_auto
        ),
        (l.scheme, l.appearance, l.paint, l.scheme_auto)
    );
}

/// The dock, a menu and a popover are made from the same settings: the same `Look`, so the same glass parameters and
/// sprite for a piece of the same size.
#[test]
fn the_dock_a_menu_and_a_popover_have_the_same_glass_for_the_same_settings() {
    use crate::glass_window::look::{base_params, sprite_look};
    for scheme in [Scheme::Light, Scheme::Dark, Scheme::Auto] {
        let g = Glass {
            appearance: 0.7,
            opacity: 0.85,
            edge_dark: 0.4,
            ..glass(scheme)
        };
        let dock = look(&g, &Env::default());
        let popup = popup_look(dock, Some(&dock));
        assert_eq!(popup, dock, "{scheme:?}");
        let size = [300.0, 200.0];
        assert_eq!(
            sprite_look(&popup, size, 14.0, 96),
            sprite_look(&dock, size, 14.0, 96)
        );
        assert_eq!(
            format!("{:?}", base_params(&popup, size, 14.0, 96)),
            format!("{:?}", base_params(&dock, size, 14.0, 96))
        );
    }
}

#[test]
fn under_auto_a_popup_takes_the_scheme_the_dock_shows_and_nothing_else() {
    let l = look(
        &glass(Scheme::Auto),
        &Env {
            dark_theme: false,
            ..Env::default()
        },
    );
    assert_eq!(l.scheme, 1.0, "the Windows theme is light");
    // Refraction chose dark from the backdrop under the dock.
    let dock = Look { scheme: 0.0, ..l };
    let popup = popup_look(l, Some(&dock));
    assert_eq!(popup.scheme, 0.0);
    assert_eq!(
        Look {
            scheme: l.scheme,
            ..popup
        },
        l,
        "only the scheme differs"
    );
    // No dock: the theme's scheme.
    assert_eq!(popup_look(l, None), l);
    // A dock in the middle of a cross-fade: the popup is never a half grey, it takes the nearer end.
    assert_eq!(popup_look(l, Some(&Look { scheme: 0.3, ..l })).scheme, 0.0);
    assert_eq!(popup_look(l, Some(&Look { scheme: 0.7, ..l })).scheme, 1.0);
    assert_eq!(popup_look(l, Some(&Look { scheme: 0.5, ..l })).scheme, 1.0);
    // A fixed scheme is not touched, nor is a tint or high contrast.
    let fixed = look(&glass(Scheme::Light), &Env::default());
    assert_eq!(popup_look(fixed, Some(&dock)), fixed);
    let tint = look(
        &glass(Scheme::Auto),
        &Env {
            advanced_effects: false,
            ..Env::default()
        },
    );
    assert_eq!(popup_look(tint, Some(&dock)), tint);
}

#[test]
fn a_colorref_is_blue_green_red() {
    assert_eq!(colorref_rgb(0x00FF_0000), [0.0, 0.0, 1.0]);
    assert_eq!(colorref_rgb(0x0000_FF00), [0.0, 1.0, 0.0]);
    assert_eq!(colorref_rgb(0x0000_00FF), [1.0, 0.0, 0.0]);
    assert_eq!(colorref_rgb(0x00FF_FFFF), [1.0, 1.0, 1.0]);
}

#[test]
fn a_piece_becomes_its_float_rectangle() {
    let p = Piece {
        rect: Rect {
            left: 6,
            top: 5,
            right: 226,
            bottom: 37,
        },
        radius: 16,
    };
    assert_eq!(
        piece_rect(&p),
        RectF {
            x: 6.0,
            y: 5.0,
            w: 220.0,
            h: 32.0
        }
    );
}

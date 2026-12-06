use super::*;

fn hc() -> Hc {
    Hc {
        text: [1.0, 1.0, 0.0, 1.0],
        highlight: [0.0, 1.0, 1.0, 1.0],
        highlight_text: [0.0, 0.0, 0.0, 1.0],
        gray: [0.5, 0.5, 0.5, 1.0],
    }
}

#[test]
fn px_scales_to_the_nearest_pixel() {
    assert_eq!(px(14, 96), 14);
    assert_eq!(px(14, 144), 21);
    assert_eq!(px(9, 120), 11); // 11.25
    assert_eq!(px(28, 192), 56);
}

#[test]
fn text_styles_follow_the_scale() {
    let s = styles(144);
    assert_eq!((s.label.px, s.hint.px, s.header.px), (20, 18, 18));
    assert_eq!(styles(96).label.px, 13);
}

#[test]
fn a_dark_veil_gets_light_ink_and_a_light_veil_dark_ink() {
    let dark = palette(
        &Look {
            scheme: 0.0,
            ..Look::default()
        },
        &hc(),
    );
    let light = palette(
        &Look {
            scheme: 1.0,
            ..Look::default()
        },
        &hc(),
    );
    assert!(dark.text[0] > 0.9 && light.text[0] < 0.1);
    assert!(dark.dim[3] < dark.text[3] && dark.disabled[3] < dark.dim[3]);
    assert!(light.plate[3] > 0.0 && light.plate[3] < light.text[3]);
}

/// The menus' and popovers' plate is the top bar's, hovered and pressed: one look under the pointer everywhere.
#[test]
fn the_plate_is_the_top_bars_plate_hovered_and_pressed() {
    use crate::top_bar::style::{plate_rgba, Ink};
    for (scheme, ink) in [(0.0, Ink::Light), (1.0, Ink::Dark)] {
        let p = palette(
            &Look {
                scheme,
                ..Look::default()
            },
            &hc(),
        );
        let close = |a: [f32; 4], b: [f32; 4]| a.iter().zip(&b).all(|(x, y)| (x - y).abs() < 1e-6);
        assert!(
            close(p.plate_of(false), plate_rgba(ink, false)),
            "{scheme}: {:?}",
            p.plate
        );
        assert!(
            close(p.plate_of(true), plate_rgba(ink, true)),
            "{scheme}: {:?}",
            p.plate_pressed
        );
        assert!(p.plate_pressed[3] > p.plate[3]);
    }
    let look = Look {
        paint: Paint::HighContrast([0.0; 3]),
        ..Look::default()
    };
    let hc_pal = palette(&look, &hc());
    assert_eq!(
        (hc_pal.plate_of(false), hc_pal.plate_of(true)),
        (hc().highlight, hc().highlight)
    );
}

#[test]
fn accent_highlights_fill_the_lit_row_and_give_it_the_ink_for_the_accent() {
    let look = Look::default();
    // Off: the palette as it is.
    assert_eq!(menu_palette(&look, &hc(), None), palette(&look, &hc()));
    let base = palette(&look, &hc());
    // Dark blue: opaque plate, white ink; the other colours stay.
    let blue = [0.2, 0.4, 1.0];
    let p = menu_palette(&look, &hc(), Some(blue));
    assert_eq!(p.plate_of(false), [0.2, 0.4, 1.0, 1.0]);
    assert_eq!(p.plate_of(true), [0.2, 0.4, 1.0, 1.0]);
    assert_eq!(p.plate_text, [1.0; 4]);
    assert_eq!(
        (p.text, p.dim, p.disabled, p.separator),
        (base.text, base.dim, base.disabled, base.separator)
    );
    // Yellow: near-black ink.
    let p = menu_palette(&look, &hc(), Some([1.0, 0.9, 0.0]));
    assert_eq!(p.plate_text[..3], crate::top_bar::style::DARK_TEXT);
}

#[test]
fn accent_highlights_leave_high_contrast_alone() {
    let look = Look {
        paint: Paint::HighContrast([0.0; 3]),
        ..Look::default()
    };
    assert_eq!(
        menu_palette(&look, &hc(), Some([0.2, 0.4, 1.0])),
        palette(&look, &hc())
    );
}

#[test]
fn high_contrast_uses_the_system_colours() {
    let look = Look {
        paint: Paint::HighContrast([0.0, 0.0, 0.0]),
        ..Look::default()
    };
    let p = palette(&look, &hc());
    assert_eq!(p.text, hc().text);
    assert_eq!(p.plate, hc().highlight);
    assert_eq!(p.plate_text, hc().highlight_text);
    assert_eq!((p.dim, p.disabled), (hc().gray, hc().gray));
}

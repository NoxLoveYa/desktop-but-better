use super::*;
use crate::Flavor;

fn white(a: u8) -> Color32 {
    Color32::from_white_alpha(a)
}

fn black(a: u8) -> Color32 {
    Color32::from_black_alpha(a)
}

#[test]
fn the_classic_palette_stays_classic() {
    for dark in [true, false] {
        let p = palette(dark);
        assert_eq!(p.surface, Surface::Classic);
        assert_eq!(p.hero_fill, p.card_fill);
        assert_eq!(p.selected_text, p.text);
        assert_eq!(palette_for(Flavor::Classic, dark).card_fill, p.card_fill);
    }
}

/// The ink and plates of `visual-design.md` 4: "0.17 white or 0.11 black, 1.6 times that pressed", text 0.92, dim 0.55,
/// separators 0.16 / 0.12 (`docs/settings-glass.md` 5.3).
#[test]
fn the_glass_palette_has_the_menu_ink() {
    let dark = glass_palette(0.0, ACCENT, false);
    assert_eq!(dark.surface, Surface::Glass);
    assert!(dark.dark);
    assert_eq!(dark.text, white(235)); // 0.92
    assert_eq!(dark.weak, white(140)); // 0.55
    assert_eq!(dark.hover, white(43)); // 0.17
    assert_eq!(dark.selected, white(69)); // 0.17 * 1.6
    assert_eq!(dark.divider, white(41)); // 0.16
    assert_eq!(dark.hairline, white(41));
    assert_eq!(dark.track, white(56)); // 0.22

    let light = glass_palette(1.0, ACCENT, false);
    assert!(!light.dark);
    assert_eq!(light.text, black(235));
    assert_eq!(light.weak, black(140));
    assert_eq!(light.hover, black(28)); // 0.11
    assert_eq!(light.selected, black(45)); // 0.11 * 1.6
    assert_eq!(light.divider, black(31)); // 0.12
    assert_eq!(light.track, black(41)); // 0.16
}

/// The veils of the plates (5.2): sidebar 0.04 / 0.20, card 0.06 / 0.35, hero 0.10 / 0.45, all white.
#[test]
fn the_glass_palette_has_the_plate_veils() {
    let dark = glass_palette(0.0, ACCENT, false);
    assert_eq!(dark.sidebar_fill, white(10));
    assert_eq!(dark.card_fill, white(15));
    assert_eq!(dark.hero_fill, white(26));
    assert_eq!(dark.control, white(26)); // pill 0.10
    let light = glass_palette(1.0, ACCENT, false);
    assert_eq!(light.sidebar_fill, white(51));
    assert_eq!(light.card_fill, white(89));
    assert_eq!(light.hero_fill, white(115));
    assert_eq!(light.control, white(140)); // pill 0.55
                                           // Hover is 1.6 times the rest, capped at opaque.
    assert_eq!(light.control_hover, white(224));
    assert_eq!(light.control_active, white(255));
}

#[test]
fn the_scheme_cross_fade_is_linear_and_flips_at_one_half() {
    let (d, l) = (
        glass_palette(0.0, ACCENT, false),
        glass_palette(1.0, ACCENT, false),
    );
    let mid = glass_palette(0.5, ACCENT, false);
    assert!(!mid.dark);
    assert!(glass_palette(0.49, ACCENT, false).dark);
    assert_eq!(mid.card_fill, lerp_color(d.card_fill, l.card_fill, 0.5));
    assert_eq!(mid.card_fill.a(), 52); // (15 + 89) / 2
                                       // Out of range is clamped.
    assert_eq!(glass_palette(-3.0, ACCENT, false).text, d.text);
    assert_eq!(glass_palette(9.0, ACCENT, false).text, l.text);
}

#[test]
fn the_accent_lights_the_selected_row_only_with_highlights() {
    let accent = Color32::from_rgb(0xff, 0xd0, 0x40);
    let plain = glass_palette(0.0, accent, false);
    assert_eq!(plain.accent, accent);
    assert_eq!(plain.selected, white(69));
    assert_eq!(plain.selected_text, plain.text);
    let lit = glass_palette(0.0, accent, true);
    assert_eq!(lit.selected, accent);
    assert_eq!(lit.selected_text, lit.on_accent);
}

/// The ink on the accent: white under a luma of 0.6, else near-black; the default accent takes white.
#[test]
fn the_ink_on_the_accent_switches_at_luma_0_6() {
    assert_eq!(on_accent(ACCENT), Color32::WHITE);
    assert_eq!(
        on_accent(Color32::from_rgb(0xff, 0xd0, 0x40)),
        Color32::from_rgb(22, 22, 26)
    );
    assert_eq!(on_accent(Color32::BLACK), Color32::WHITE);
    // Just under and just over 0.6 of a grey.
    assert_eq!(on_accent(Color32::from_gray(152)), Color32::WHITE);
    assert_eq!(
        on_accent(Color32::from_gray(154)),
        Color32::from_rgb(22, 22, 26)
    );
}

#[test]
fn the_glass_flavor_uses_the_glass_palette() {
    let p = palette_for(Flavor::Glass, false);
    assert_eq!(p.surface, Surface::Glass);
    assert!(!p.dark);
    assert_eq!(p.accent, ACCENT);
}

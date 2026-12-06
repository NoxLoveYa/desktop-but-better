use super::*;

fn rgb(r: u8, g: u8, b: u8) -> Color {
    Color {
        A: 255,
        R: r,
        G: g,
        B: b,
    }
}

#[test]
fn the_accent_is_its_three_colour_bytes() {
    let c = Color {
        A: 0x80,
        R: 0x3D,
        G: 0x7B,
        B: 0xFF,
    };
    assert_eq!(accent_rgb(c), [0x3D, 0x7B, 0xFF]);
}

#[test]
fn a_light_foreground_means_a_dark_theme() {
    assert!(is_dark_theme(rgb(255, 255, 255)));
    assert!(!is_dark_theme(rgb(0, 0, 0)));
    // Windows' own pairs: white text on the dark theme, near-black on the light one.
    assert!(is_dark_theme(rgb(0xF3, 0xF3, 0xF3)));
    assert!(!is_dark_theme(rgb(0x1B, 0x1B, 0x1B)));
}

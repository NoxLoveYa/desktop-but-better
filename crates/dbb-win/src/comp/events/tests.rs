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
fn a_light_foreground_means_a_dark_theme() {
    assert!(is_dark_theme(rgb(255, 255, 255)));
    assert!(!is_dark_theme(rgb(0, 0, 0)));
    // Windows' own pairs: white text on the dark theme, near-black on the light one.
    assert!(is_dark_theme(rgb(0xF3, 0xF3, 0xF3)));
    assert!(!is_dark_theme(rgb(0x1B, 0x1B, 0x1B)));
}

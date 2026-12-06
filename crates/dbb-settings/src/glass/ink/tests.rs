use dbb_config::{Accent as Setting, AccentColor};
use egui::Color32;

use super::*;
use crate::ui::theme::glass_palette;

fn setting(color: AccentColor, highlights: bool) -> Setting {
    Setting { color, highlights }
}

#[test]
fn the_accent_is_resolved_the_way_the_shell_resolves_it() {
    let blue = Color32::from_rgb(0x3d, 0x7b, 0xff);
    assert_eq!(
        Accent::resolve(&setting(AccentColor::Default, false), Some([1, 2, 3])).color,
        blue,
        "default is #3D7BFF whatever Windows says"
    );
    assert_eq!(Accent::default().color, blue);
    let system = setting(AccentColor::System, false);
    assert_eq!(
        Accent::resolve(&system, Some([10, 20, 30])).color,
        Color32::from_rgb(10, 20, 30)
    );
    assert_eq!(
        Accent::resolve(&system, None).color,
        blue,
        "an unreadable system accent gives the default"
    );
    assert_eq!(
        Accent::resolve(&setting(AccentColor::Rgb([9, 8, 7]), true), None),
        Accent {
            color: Color32::from_rgb(9, 8, 7),
            highlights: true
        }
    );
}

/// The ink on the accent: white under a luma of 0.6, else near-black (the shell's `accent::on_accent`), and the accent
/// reaches the palette.
#[test]
fn the_ink_on_the_accent_switches_at_luma_0_6() {
    let on = |c: Color32| glass_palette(0.0, c, true).on_accent;
    assert_eq!(on(Color32::from_rgb(0x3d, 0x7b, 0xff)), Color32::WHITE);
    // Luma 0.5 and 0.7 (grey: luma is the level).
    assert_eq!(on(Color32::from_gray(127)), Color32::WHITE);
    assert_eq!(on(Color32::from_gray(179)), Color32::from_rgb(22, 22, 26));
    let accent = Color32::from_rgb(200, 30, 90);
    let p = glass_palette(0.0, accent, true);
    assert_eq!(p.accent, accent);
    assert_eq!(p.selected, accent, "highlights fill the selected row");
    assert_ne!(glass_palette(0.0, accent, false).selected, accent);
}

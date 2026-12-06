use super::*;

fn accent(color: AccentColor) -> Accent {
    Accent {
        color,
        ..Accent::default()
    }
}

#[test]
fn default_is_the_dbb_blue_whatever_the_system_says() {
    assert_eq!(DEFAULT, [61.0 / 255.0, 123.0 / 255.0, 1.0]);
    assert_eq!(resolve(&Accent::default(), None), DEFAULT);
    assert_eq!(resolve(&Accent::default(), Some([255, 0, 0])), DEFAULT);
}

#[test]
fn system_takes_the_windows_accent_and_the_default_without_one() {
    let a = accent(AccentColor::System);
    assert_eq!(resolve(&a, Some([255, 136, 0])), [1.0, 136.0 / 255.0, 0.0]);
    assert_eq!(resolve(&a, None), DEFAULT);
}

#[test]
fn a_fixed_colour_ignores_the_system() {
    let a = accent(AccentColor::Rgb([0, 255, 128]));
    assert_eq!(resolve(&a, None), [0.0, 1.0, 128.0 / 255.0]);
    assert_eq!(resolve(&a, Some([1, 2, 3])), resolve(&a, None));
}

#[test]
fn highlights_need_the_key_and_no_high_contrast() {
    let on = Accent {
        color: AccentColor::System,
        highlights: true,
    };
    let sys = Some([255, 136, 0]);
    let orange = [1.0, 136.0 / 255.0, 0.0];
    assert_eq!(state(&on, sys, false), (orange, true));
    // High contrast keeps the system highlight colours: no highlights, the colour is still resolved.
    assert_eq!(state(&on, sys, true), (orange, false));
    let off = Accent {
        highlights: false,
        ..on
    };
    assert_eq!(state(&off, sys, false), (orange, false));
    assert_eq!(state(&off, None, false), (DEFAULT, false));
}

#[test]
fn the_ink_on_an_accent_follows_its_luma() {
    // The dbb blue (luma 0.47) takes white; yellow (0.93) and a light grey take near-black.
    assert_eq!(on_accent(DEFAULT), [1.0; 4]);
    let dark = [DARK_TEXT[0], DARK_TEXT[1], DARK_TEXT[2], 1.0];
    assert_eq!(on_accent([1.0, 1.0, 0.0]), dark);
    assert_eq!(on_accent([0.8, 0.8, 0.8]), dark);
    assert_eq!(on_accent([0.0, 0.0, 0.0]), [1.0; 4]);
    // Just either side of the switch (grey: luma is the grey level).
    assert_eq!(on_accent([0.59; 3]), [1.0; 4]);
    assert_eq!(on_accent([0.61; 3]), dark);
}

#[test]
fn the_painters_start_with_the_default_and_no_highlights() {
    assert_eq!(rgb(), DEFAULT);
    assert_eq!(highlight(), None);
}

#[test]
fn set_reports_a_change_and_highlights_come_only_when_asked() {
    assert!(set([1.0, 0.0, 0.0], false));
    assert_eq!(rgb(), [1.0, 0.0, 0.0]);
    assert_eq!(highlight(), None, "the colour alone is not a highlight");
    assert!(!set([1.0, 0.0, 0.0], false), "the same again is no change");
    assert!(set([1.0, 0.0, 0.0], true));
    assert_eq!(highlight(), Some([1.0, 0.0, 0.0]));
    assert!(set(DEFAULT, false));
}

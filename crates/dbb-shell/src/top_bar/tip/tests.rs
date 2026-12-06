use super::*;

#[test]
fn the_label_is_centred_on_the_icon_and_kept_on_the_monitor() {
    assert_eq!(left_of(1000, 200, 0, 1920), 900, "centred");
    assert_eq!(
        left_of(50, 200, 0, 1920),
        0,
        "near the left edge it slides in"
    );
    assert_eq!(left_of(1900, 200, 0, 1920), 1720, "near the right edge too");
    // A monitor left of the primary: negative coordinates work the same.
    assert_eq!(left_of(-100, 200, -1920, 0), -200);
    assert_eq!(left_of(-1900, 200, -1920, 0), -1920);
    // A label wider than the monitor starts at its left edge.
    assert_eq!(left_of(500, 3000, 0, 1920), 0);
}

#[test]
fn the_tool_has_the_size_a_version_5_control_accepts_and_the_width_scales_with_the_dpi() {
    // `lpReserved` is the last field: the version 5 size is the struct up to it, and smaller than the full struct.
    assert!((TOOLINFO_SIZE as usize) < size_of::<TTTOOLINFOW>());
    assert_eq!(
        TOOLINFO_SIZE as usize % size_of::<usize>(),
        0,
        "a whole number of pointer fields"
    );
    assert_eq!(scaled(480, 96), 480);
    assert_eq!(scaled(480, 192), 960);
    assert_eq!(scaled(480, 0), 480, "no dpi: 96");
}

#[test]
fn the_label_is_the_text_plus_margins_and_borders() {
    assert_eq!(width_of(100, 8), 110);
    assert_eq!(width_of(0, 0), 2);
    assert_eq!(
        width_of(-5, -3),
        2,
        "a failed measure never makes it negative"
    );
}

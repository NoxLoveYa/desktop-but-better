use super::*;

#[test]
fn the_strip_scales_with_the_layout_dpi() {
    assert_eq!(strip_thickness(37, 96), 37);
    assert_eq!(strip_thickness(37, 72), 28);
    assert_eq!(strip_thickness(37, 144), 56);
}

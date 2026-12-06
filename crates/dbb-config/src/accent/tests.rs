use super::*;

#[test]
fn the_names_and_hex_colours_parse_in_any_case() {
    assert_eq!(
        AccentColor::from_text("default"),
        Some(AccentColor::Default)
    );
    assert_eq!(AccentColor::from_text("System"), Some(AccentColor::System));
    assert_eq!(
        AccentColor::from_text("#FF8800"),
        Some(AccentColor::Rgb([0xff, 0x88, 0x00]))
    );
    assert_eq!(
        AccentColor::from_text("#3d7bff"),
        Some(AccentColor::Rgb([0x3d, 0x7b, 0xff]))
    );
}

#[test]
fn anything_else_is_refused() {
    for bad in [
        "", "#", "#fff", "#ff88001", "ff8800", "#gg0000", "#ff 800", " default", "system ", "blue",
        "#ff880é",
    ] {
        assert_eq!(AccentColor::from_text(bad), None, "{bad:?}");
    }
}

#[test]
fn the_file_form_is_lower_case_and_round_trips() {
    for c in [
        AccentColor::Default,
        AccentColor::System,
        AccentColor::Rgb([0, 0, 0]),
        AccentColor::Rgb([0xab, 0x0c, 0xff]),
    ] {
        assert_eq!(AccentColor::from_text(&c.to_text()), Some(c));
    }
    assert_eq!(AccentColor::Rgb([0xAB, 0x0C, 0xFF]).to_text(), "#ab0cff");
}

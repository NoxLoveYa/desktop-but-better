use super::*;

#[test]
fn an_extension_with_no_program_has_no_association() {
    assert!(!has_association(".dbb-no-such-extension"));
    assert!(!has_association(""));
    // Every Windows opens .exe files.
    assert!(has_association(".exe"));
}

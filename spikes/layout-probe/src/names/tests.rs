use super::*;

#[test]
fn klid_default_layout_is_the_language_id() {
    assert_eq!(klid_of(0x040C_040C), Klid::Hex("0000040C".into()));
}

#[test]
fn klid_layout_id_comes_from_the_high_word() {
    assert_eq!(klid_of(0xF002_0409), Klid::LayoutId(0x002));
}

#[test]
fn klid_device_id_keeps_both_words() {
    assert_eq!(klid_of(0x0001_0409), Klid::Hex("00010409".into()));
}

#[test]
fn clean_drops_control_characters_and_caps_at_64() {
    assert_eq!(clean("a\u{7}b\n"), "ab");
    assert_eq!(clean(&"x".repeat(100)).chars().count(), 64);
}

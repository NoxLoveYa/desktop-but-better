use super::*;

#[test]
fn classic_class_of_device() {
    assert_eq!(kind_of(Some(4), None, None), Kind::Headphones);
    assert_eq!(kind_of(Some(2), None, None), Kind::Phone);
    // Peripheral, minor bits 6..7 = 01 and 10; bits 2..5 = 0001 and 0010.
    assert_eq!(kind_of(Some(5), Some(0b0100_0000), None), Kind::Keyboard);
    assert_eq!(kind_of(Some(5), Some(0b1000_0000), None), Kind::Mouse);
    assert_eq!(kind_of(Some(5), Some(0b0000_0100), None), Kind::Gamepad);
    assert_eq!(kind_of(Some(5), Some(0b0000_1000), None), Kind::Gamepad);
    assert_eq!(kind_of(Some(5), Some(0), None), Kind::Other);
}

#[test]
fn le_appearance() {
    assert_eq!(kind_of(None, None, Some(0x03C1)), Kind::Keyboard);
    assert_eq!(kind_of(None, None, Some(0x03C2)), Kind::Mouse);
    assert_eq!(kind_of(None, None, Some(0x03C3)), Kind::Gamepad);
    assert_eq!(kind_of(None, None, Some(0x03C4)), Kind::Gamepad);
    assert_eq!(kind_of(None, None, Some(0x0941)), Kind::Headphones);
    assert_eq!(kind_of(None, None, Some(0x0000)), Kind::Other);
    assert_eq!(kind_of(None, None, None), Kind::Other);
}

#[test]
fn aqs_matches_the_spec_text() {
    let s = aqs_spec().to_string();
    assert!(s.starts_with(
        "(System.Devices.Aep.ProtocolId:=\"{e0cbf06c-cd8b-4647-bb8a-263b43f0f974}\" OR "
    ));
    assert!(s.ends_with("System.Devices.Aep.IsPaired:=System.StructuredQueryType.Boolean#True"));
    assert_eq!(aqs().to_string(), format!("{s} AND {NO_INQUIRY}"));
}

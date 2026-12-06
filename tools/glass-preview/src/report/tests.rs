use super::*;

#[test]
fn stamp_is_well_formed() {
    let s = utc_stamp();
    assert_eq!(s.len(), 19, "{s}");
    assert!(s.starts_with("20"), "{s}");
}

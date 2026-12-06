use super::*;
#[test]
fn limits_are_inclusive() {
    assert!(Limit::at_least(0.55).contains(0.55) && !Limit::at_least(0.55).contains(0.5));
    assert!(Limit::at_most(0.12).contains(0.0) && !Limit::at_most(0.12).contains(0.13));
    let band = Limit::between(0.2, 0.5);
    assert!(band.contains(0.2) && band.contains(0.5) && !band.contains(0.51));
    assert!(!Limit::at_least(0.6).contains(f64::NAN));
    assert_eq!(Limit::between(0.2, 0.5).text(), "0.2 .. 0.5");
}

#[test]
fn straight_inset_keeps_the_box_inside_the_corner() {
    // r = 60, first row 6: the corner is 34 px in; plus 60 + 3.
    assert_eq!(straight_inset(60.0, 6), 34 + 63);
    // Below the corner arc only the box half width and the slack remain.
    assert_eq!(straight_inset(60.0, 60), 63);
    assert_eq!(straight_inset(0.0, 6), 63);
}

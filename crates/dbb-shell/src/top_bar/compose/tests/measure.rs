use super::*;

/// A face whose `1` is 3 px narrower than the other digits (7 px), the colon 4 px, other characters 7 px.
struct Proportional;

impl Measure for Proportional {
    fn image(&self, text: &str, _: TextStyle) -> Option<[i32; 2]> {
        let ink: i32 = text
            .chars()
            .map(|c| match c {
                '1' => 4,
                ':' => 4,
                _ => 7,
            })
            .sum();
        (!text.is_empty()).then_some([ink + 2 * TEXT_PAD, 21])
    }
}

#[test]
fn the_clock_plate_does_not_move_or_resize_as_the_time_changes() {
    let at = |clock: &str| {
        compose(
            &Inputs {
                clock: clock.into(),
                ..inputs()
            },
            &Proportional,
        )
    };
    let (narrow, wide) = (at("11:11"), at("20:08"));
    let (a, b) = (
        narrow.area(Item::Clock).unwrap(),
        wide.area(Item::Clock).unwrap(),
    );
    assert_eq!(
        a, b,
        "the same click area for the narrowest and the widest time"
    );
    // Reserved: 4 digits of 7 px and a colon of 4 px, plus the padding on both sides; centred on the bar.
    assert_eq!(a.width(), 4 * 7 + 4 + 14);
    assert_eq!(a.left, (1920 - a.width()) / 2);
    // The text starts at the plate's left padding whatever it says.
    let (x_narrow, x_wide) = (
        narrow.clock.unwrap().origin[0],
        wide.clock.unwrap().origin[0],
    );
    assert_eq!(x_narrow, x_wide);
    assert_eq!(x_wide, (a.left + 7 - 2) as f32);
}

#[test]
fn zero_percent_opacity_has_no_background_piece() {
    for (on, pct, shown) in [
        (false, 70, false),
        (false, 0, false),
        (true, 0, false),
        (true, 1, true),
        (true, 100, true),
    ] {
        assert_eq!(background_shown(on, pct), shown, "on {on}, {pct} %");
        let piece = background(background_shown(on, pct), 1920, 37);
        assert_eq!(piece.is_some(), shown, "on {on}, {pct} %");
    }
}

#[test]
fn a_failed_measure_leaves_the_text_out_not_the_logo() {
    struct Nothing;
    impl Measure for Nothing {
        fn image(&self, _: &str, _: TextStyle) -> Option<[i32; 2]> {
            None
        }
    }
    let f = compose(&inputs(), &Nothing);
    assert!(f.name.is_none() && f.clock.is_none());
    assert!(f.bell.is_some() && f.area(Item::Logo).is_some());
}

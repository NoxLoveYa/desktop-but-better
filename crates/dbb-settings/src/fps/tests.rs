use super::*;

fn display(device: &str, hz: u32, primary: bool) -> Display {
    Display {
        device: device.into(),
        refresh_hz: hz,
        primary,
    }
}

#[test]
fn the_slider_runs_from_25_to_100_percent_in_steps_of_5() {
    assert_eq!(percent_range(), 25.0..=100.0);
    assert_eq!(STEP_PERCENT, 5.0);
}

#[test]
fn the_value_text_shows_the_resulting_frames_per_second() {
    assert_eq!(value_text(0.5, 279), "50 % \u{b7} 140 fps of 279 Hz");
    assert_eq!(
        value_text(0.25, 60),
        "25 % \u{b7} 60 fps of 60 Hz",
        "never below 60 fps"
    );
    assert_eq!(value_text(0.25, 144), "25 % \u{b7} 60 fps of 144 Hz");
    assert_eq!(value_text(0.75, 144), "75 % \u{b7} 108 fps of 144 Hz");
    assert_eq!(value_text(1.0, 279), "100 % \u{b7} 279 fps of 279 Hz");
    assert_eq!(
        value_text(0.5, 0),
        "50 % \u{b7} 60 fps of 60 Hz (assumed)",
        "no rate: 60 Hz, as the shell assumes"
    );
    assert_eq!(value_text(1.0, 0), "100 % \u{b7} 60 fps of 60 Hz (assumed)");
}

#[test]
fn rows_are_named_by_number_and_say_which_is_primary() {
    let a = display(r"\\.\DISPLAY1", 279, true);
    let b = display(r"\\.\DISPLAY12", 60, false);
    assert_eq!(label(&a), "Monitor 1 (primary)");
    assert_eq!(label(&b), "Monitor 12");
    assert_eq!(detail(&a), "\\\\.\\DISPLAY1 \u{b7} 279 Hz");
    assert_eq!(
        detail(&display(r"\\.\DISPLAY3", 0, false)),
        "\\\\.\\DISPLAY3 \u{b7} refresh rate unknown"
    );
    assert_eq!(label(&display("odd", 60, false)), "odd");
    assert_eq!(number(r"\\.\DISPLAY12"), Some(12));
    assert_eq!(number("odd"), None);
}

#[test]
fn monitors_are_listed_by_number() {
    let list = sorted(vec![
        display(r"\\.\DISPLAY10", 60, false),
        display("odd", 60, false),
        display(r"\\.\DISPLAY2", 60, false),
        display(r"\\.\DISPLAY1", 60, true),
    ]);
    let names: Vec<&str> = list.iter().map(|d| d.device.as_str()).collect();
    assert_eq!(
        names,
        [r"\\.\DISPLAY1", r"\\.\DISPLAY2", r"\\.\DISPLAY10", "odd"]
    );
}

#[test]
fn a_slider_move_changes_one_monitor_and_keeps_the_others() {
    let mut now = FpsRatio::default();
    now.set(r"\\.\DISPLAY9", 0.3); // a monitor that is not connected
    let next = with_percent(&now, r"\\.\DISPLAY1", 75.0);
    assert_eq!(next.get(r"\\.\DISPLAY1"), 0.75);
    assert_eq!(
        next.get(r"\\.\DISPLAY9"),
        0.3,
        "an absent monitor keeps its value"
    );
    // Back to the default (50 %): the entry goes, the file stays small.
    let back = with_percent(&next, r"\\.\DISPLAY1", 50.0);
    assert!(!back.monitors.contains_key(r"\\.\DISPLAY1"));
}

#[test]
fn percent_and_ratio_agree_on_every_step() {
    let mut p = 25.0;
    while p <= 100.0 {
        assert_eq!(percent(ratio_of_percent(p)), p);
        p += STEP_PERCENT;
    }
}

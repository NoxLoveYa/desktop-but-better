//! `motion.fps_ratio`: the per-monitor object, its single-number form, clamping, the round trip and the change report.

use serde_json::json;

use super::*;

const D1: &str = r"\\.\DISPLAY1";
const D2: &str = r"\\.\DISPLAY2";

fn motion(json: &str) -> Parsed {
    parse(&format!(r#"{{"motion": {{"fps_ratio": {json}}}}}"#)).unwrap()
}

#[test]
fn a_file_without_the_key_gets_half_and_no_warning() {
    let p = parse(r#"{"motion": {"speed": 1.5}}"#).unwrap();
    assert!(p.warnings.is_empty(), "{:?}", p.warnings);
    assert_eq!(p.settings.motion.fps_ratio, FpsRatio::default());
    assert_eq!(p.settings.motion.fps_ratio.get(D1), 0.5);
}

#[test]
fn the_default_is_written_without_a_star_so_a_later_default_reaches_the_file() {
    let v = to_value(&Settings::default());
    assert_eq!(v["motion"]["fps_ratio"], json!({}));
    let mut s = Settings::default();
    s.motion.fps_ratio.default = 0.75;
    assert_eq!(
        to_value(&s)["motion"]["fps_ratio"],
        json!({"*": 0.75}),
        "a star that differs from the code default is kept"
    );
    // An empty object reads as the default.
    let p = motion("{}");
    assert!(p.warnings.is_empty(), "{:?}", p.warnings);
    assert_eq!(p.settings.motion.fps_ratio, FpsRatio::default());
}

#[test]
fn the_object_reads_each_monitor_and_the_star() {
    let p = motion(r#"{"*": 0.75, "\\\\.\\DISPLAY1": 0.5, "\\\\.\\DISPLAY2": 1.0}"#);
    assert!(p.warnings.is_empty(), "{:?}", p.warnings);
    let f = &p.settings.motion.fps_ratio;
    assert_eq!(f.default, 0.75);
    assert_eq!(f.get(D1), 0.5);
    assert_eq!(
        f.get(D2),
        1.0,
        "an entry of its own that differs from the star"
    );
    assert_eq!(f.get(r"\\.\DISPLAY3"), 0.75, "the star for the rest");
}

#[test]
fn an_entry_that_repeats_the_star_is_dropped() {
    let p = motion(r#"{"*": 0.5, "\\\\.\\DISPLAY1": 0.5}"#);
    assert!(p.settings.motion.fps_ratio.monitors.is_empty());
}

#[test]
fn a_single_number_is_the_ratio_of_every_monitor() {
    let p = motion("0.5");
    assert!(p.warnings.is_empty(), "{:?}", p.warnings);
    assert_eq!(p.settings.motion.fps_ratio.get(D1), 0.5);
    assert_eq!(p.settings.motion.fps_ratio.get(D2), 0.5);
}

#[test]
fn numbers_outside_the_range_are_clamped_with_a_warning_on_the_key() {
    let p = motion(r#"{"*": 3, "\\\\.\\DISPLAY1": 0.05}"#);
    let f = &p.settings.motion.fps_ratio;
    assert_eq!((f.default, f.get(D1)), (1.0, 0.25));
    assert_eq!(p.warnings.len(), 2, "{:?}", p.warnings);
    // The text before the first colon is the key (`dbb-settings` marks it as one the file holds badly).
    for w in &p.warnings {
        assert!(w.starts_with("motion.fps_ratio:"), "{w}");
        assert!(w.contains("clamped"), "{w}");
    }
    let p = motion("0.1");
    assert_eq!(p.settings.motion.fps_ratio.default, 0.25);
    assert_eq!(p.warnings.len(), 1);
}

#[test]
fn bad_kinds_are_dropped_with_a_warning() {
    let p = motion(r#"{"\\\\.\\DISPLAY1": "half", "\\\\.\\DISPLAY2": 0.5, "*": null}"#);
    let f = &p.settings.motion.fps_ratio;
    assert_eq!(f.get(D2), 0.5);
    assert_eq!((f.get(D1), f.default), (0.5, 0.5));
    assert_eq!(p.warnings.len(), 2, "{:?}", p.warnings);
    for bad in ["true", r#""half""#, "[]", "null"] {
        let p = motion(bad);
        assert_eq!(p.settings.motion.fps_ratio, FpsRatio::default(), "{bad}");
        assert_eq!(p.warnings.len(), 1, "{bad}: {:?}", p.warnings);
    }
}

#[test]
fn the_ratios_survive_a_round_trip() {
    let mut s = Settings::default();
    s.motion.fps_ratio.default = 0.9;
    s.motion.fps_ratio.set(D1, 0.55);
    s.motion.fps_ratio.set(D2, 0.25);
    let text = to_json(&s);
    let p = parse(&text).unwrap();
    assert!(p.warnings.is_empty(), "{:?}", p.warnings);
    assert_eq!(p.settings, s);
}

#[test]
fn an_edit_is_one_changed_key_and_the_object_is_one_value() {
    let old = Settings::default();
    let mut new = old.clone();
    new.motion.fps_ratio.set(D1, 0.75);
    assert_eq!(changed_keys(&old, &new), ["motion.fps_ratio"]);
    let mut root = Obj::new();
    apply_changes(&mut root, &old, &new, &[]);
    assert_eq!(
        Value::Object(root),
        json!({"motion": {"fps_ratio": {"\\\\.\\DISPLAY1": 0.75}}})
    );
}

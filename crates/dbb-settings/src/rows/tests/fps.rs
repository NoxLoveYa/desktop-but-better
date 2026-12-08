//! `motion.fps_ratio`: no row of the table (the Animation frame rate card draws it), read and written through `get` and
//! `set` and the model's queue like every other key.

use dbb_config::{changed_keys, FpsRatio};

use super::*;
use crate::model::{Edit, Model};

const D1: &str = r"\\.\DISPLAY1";
const D2: &str = r"\\.\DISPLAY2";

fn three_quarters_on_d1() -> FpsRatio {
    let mut r = FpsRatio::default();
    r.set(D1, 0.75);
    r
}

#[test]
fn the_key_has_no_row_and_reads_the_ratios() {
    assert!(row_of("motion.fps_ratio").is_none());
    let mut s = Settings::default();
    assert_eq!(
        get(&s, "motion.fps_ratio"),
        Some(Value::Ratios(FpsRatio::default()))
    );
    s.motion.fps_ratio = three_quarters_on_d1();
    assert_eq!(
        get(&s, "motion.fps_ratio"),
        Some(Value::Ratios(three_quarters_on_d1()))
    );
}

#[test]
fn set_stores_the_ratios_and_changes_only_that_key() {
    let base = Settings::default();
    let mut s = base.clone();
    assert!(set(
        &mut s,
        "motion.fps_ratio",
        &Value::Ratios(three_quarters_on_d1())
    ));
    assert_eq!(s.motion.fps_ratio.get(D1), 0.75);
    assert_eq!(changed_keys(&base, &s), ["motion.fps_ratio"]);
}

#[test]
fn set_clamps_every_ratio_and_refuses_another_kind_of_value() {
    let mut wild = FpsRatio {
        default: 7.0,
        ..FpsRatio::default()
    };
    wild.monitors.insert(D1.into(), 0.01);
    wild.monitors.insert(D2.into(), 7.0);
    let mut s = Settings::default();
    assert!(set(&mut s, "motion.fps_ratio", &Value::Ratios(wild)));
    assert_eq!(s.motion.fps_ratio.default, 1.0);
    assert_eq!(s.motion.fps_ratio.get(D1), 0.25);
    assert!(
        !s.motion.fps_ratio.monitors.contains_key(D2),
        "7 clamps to the default and says nothing"
    );
    let before = s.clone();
    assert!(!set(&mut s, "motion.fps_ratio", &Value::Num(0.5)));
    assert!(!set(&mut s, "motion.fps_ratio", &Value::Bool(true)));
    assert_eq!(s, before);
}

#[test]
fn a_slider_move_queues_one_edit_and_the_same_value_again_queues_nothing() {
    let mut m = Model::default();
    assert!(m.change("motion.fps_ratio", Value::Ratios(three_quarters_on_d1())));
    assert!(
        !m.change("motion.fps_ratio", Value::Ratios(three_quarters_on_d1())),
        "the slider re-reports the same value every frame"
    );
    assert_eq!(
        m.queue.take(),
        [Edit {
            key: "motion.fps_ratio",
            value: Value::Ratios(three_quarters_on_d1())
        }]
    );
}

#[test]
fn the_write_keeps_a_monitor_that_is_not_connected() {
    let dir = std::env::temp_dir().join(format!("dbb-settings-fps-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("settings.json");
    dbb_config::atomic_write(
        &path,
        "{\"motion\": {\"fps_ratio\": {\"*\": 1.0, \"\\\\\\\\.\\\\DISPLAY9\": 0.3}}}\n",
    )
    .unwrap();
    let mut m = Model::new(dbb_config::load(&path).unwrap().settings);
    // The card sets DISPLAY1 on top of what the file holds; DISPLAY9 is not listed but stays.
    let mut next = m.settings.motion.fps_ratio.clone();
    next.set(D1, 0.5);
    assert!(m.change("motion.fps_ratio", Value::Ratios(next)));
    m.flush(&path).unwrap();
    let back = dbb_config::load(&path).unwrap().settings.motion.fps_ratio;
    assert_eq!(back.get(D1), 0.5);
    assert_eq!(back.get(r"\\.\DISPLAY9"), 0.3);
    let _ = std::fs::remove_dir_all(&dir);
}

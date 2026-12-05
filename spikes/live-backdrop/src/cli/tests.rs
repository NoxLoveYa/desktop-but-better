//! Tests of the command line.

use super::*;

fn parse_str(s: &str) -> Result<Option<Args>, String> {
    let v: Vec<String> = s.split_whitespace().map(String::from).collect();
    parse(&v)
}

#[test]
fn defaults() {
    let a = parse_str("").unwrap().unwrap();
    assert_eq!(a.source, SourceKind::Snapshot);
    assert_eq!((a.bar, a.scale, a.runs, a.steps), (Bar::TopBar, 1, 30, 12));
    assert!(a.test.is_none() && !a.needs_stage());
}

#[test]
fn full_line() {
    let a = parse_str(
        "--source monitor --bar dock --scale 2 --appearance 1 --hide under --test drag --expect fail --runs 5 --steps 8 --secs 3",
    )
    .unwrap()
    .unwrap();
    assert_eq!(a.source, SourceKind::Monitor);
    assert_eq!((a.bar, a.scale, a.hide), (Bar::Dock, 2, HideMode::Under));
    assert_eq!(a.test, Some(TestKind::Drag));
    assert!(a.expect_fail && a.needs_stage());
    assert_eq!((a.runs, a.steps, a.secs), (5, 8, Some(3)));
}

#[test]
fn lb4_options_and_their_defaults() {
    let a = parse_str("").unwrap().unwrap();
    assert!(a.gpu_path);
    assert_eq!((a.effective_fps_cap(), a.fullscreen_switch_on()), (60, true));
    let a = parse_str("--gpu-path off --fps-cap 30 --fullscreen-switch off").unwrap().unwrap();
    assert!(!a.gpu_path);
    assert_eq!((a.effective_fps_cap(), a.fullscreen_switch_on()), (30, false));
    // The latency tests run uncapped and without the switch unless asked.
    let a = parse_str("--test drag").unwrap().unwrap();
    assert_eq!((a.effective_fps_cap(), a.fullscreen_switch_on()), (0, false));
    let a = parse_str("--test drag --fps-cap 60").unwrap().unwrap();
    assert_eq!(a.effective_fps_cap(), 60);
    // The new tests: capped, and the fullscreen test has its switch.
    let a = parse_str("--test cap").unwrap().unwrap();
    assert_eq!((a.test, a.effective_fps_cap(), a.fullscreen_switch_on()), (Some(TestKind::Cap), 60, false));
    let a = parse_str("--test fullscreen").unwrap().unwrap();
    assert!(a.fullscreen_switch_on() && a.needs_stage());
}

#[test]
fn lb2b_2_options_and_their_defaults() {
    let a = parse_str("--test anim-measure").unwrap().unwrap();
    assert_eq!(a.test, Some(TestKind::AnimMeasure));
    assert!(!a.needs_stage(), "anim-measure makes its own stage");
    assert_eq!(
        a.anim,
        AnimArgs {
            kinds: None,
            events: None,
            runs: 10,
            other_runs: 3,
            at: None,
            size: None,
            cycles: 20,
            backdrop: Backdrop::White
        }
    );
    let a = parse_str(
        "--test anim-measure --anim-kinds framed,dialog --anim-events open,restore-down --anim-runs 5 --anim-other-runs 2 --anim-at 300,200 --anim-size 300,150",
    )
    .unwrap()
    .unwrap();
    assert_eq!(a.anim.kinds, Some(vec!["framed".to_string(), "dialog".to_string()]));
    assert_eq!(a.anim.events, Some(vec!["open".to_string(), "restore-down".to_string()]));
    assert_eq!((a.anim.runs, a.anim.other_runs), (5, 2));
    assert_eq!((a.anim.at, a.anim.size), (Some((300, 200)), Some((300, 150))));
    // The Mica test needs the stage the other mirror tests use, and a mirror source.
    let m = parse_str("--source mirror-thumbs --test mica").unwrap().unwrap();
    assert_eq!(m.test, Some(TestKind::Mica));
    assert!(m.needs_stage());
}

#[test]
fn the_window_animation_test_is_anim_with_events_or_anim_window() {
    // Without --anim-events `--test anim` is the A3 latency test, uncapped like the other latency tests.
    let a = parse_str("--test anim").unwrap().unwrap();
    assert_eq!(a.test, Some(TestKind::Anim));
    assert!(a.needs_stage());
    // With them it is the LB2b-3 acceptance; it makes its own backdrop, and runs with the shipped cap of 60.
    for line in ["--test anim --anim-events open,hide,close", "--test anim-window"] {
        let a = parse_str(&format!("--source mirror-thumbs {line} --anim-cycles 5")).unwrap().unwrap();
        assert_eq!(a.test, Some(TestKind::AnimWindow), "{line}");
        assert!(!a.needs_stage() && a.effective_fps_cap() == 60 && !a.fullscreen_switch_on());
        assert_eq!(a.anim.cycles, 5);
    }
    assert!(parse_str("--anim-cycles x").is_err());
    let a = parse_str("--test anim-window --fps-cap 0 --anim-backdrop bars").unwrap().unwrap();
    assert_eq!((a.effective_fps_cap(), a.anim.backdrop), (0, Backdrop::Bars));
    assert!(parse_str("--anim-backdrop grey").is_err());
}

#[test]
fn the_monitor_defaults_to_the_primary_and_the_secondary_is_asked_for() {
    assert_eq!(parse_str("").unwrap().unwrap().monitor, MonitorChoice::Primary);
    let a = parse_str("--monitor secondary").unwrap().unwrap();
    assert_eq!(a.monitor, MonitorChoice::Secondary);
    assert!(parse_str("--monitor third").is_err());
}

#[test]
fn lb2b_2_options_reject_bad_input() {
    for bad in [
        "--anim-kinds nope",
        "--anim-kinds framed,nope",
        "--anim-events snap",
        "--anim-at 300",
        "--anim-at a,b",
        "--anim-size 100;200",
        "--anim-size -1,2",
        "--anim-runs x",
        "--anim-other-runs",
    ] {
        assert!(parse_str(bad).is_err(), "{bad}");
    }
}

#[test]
fn the_mirror_options_default_to_the_product_and_parse() {
    let a = parse_str("").unwrap().unwrap();
    assert_eq!(a.mirror, MirrorArgs::default());
    assert!(a.mailbox);
    let a = parse_str("--anim off --shadows off --occlude off --present auto --anim-play open,minimize --thumb-only ours,Progman --thumb-skip A,B").unwrap().unwrap();
    assert!(!a.mirror.anim && !a.mirror.shadows && !a.mirror.occlude && !a.mailbox);
    assert_eq!(a.mirror.play, Some(vec![Event::Open, Event::Minimize]));
    assert_eq!(a.mirror.only, Some(vec!["ours".to_string(), "Progman".to_string()]));
    assert_eq!(a.mirror.skip, vec!["A".to_string(), "B".to_string()]);
    assert_eq!(parse_str("--anim-play all").unwrap().unwrap().mirror.play.map(|p| p.len()), Some(7));
    assert_eq!(parse_str("--anim-play none").unwrap().unwrap().mirror.play, Some(vec![]));
    for bad in ["--anim-play reshow", "--anim-play nope", "--anim maybe", "--present fifo", "--hide alpha"] {
        assert!(parse_str(bad).is_err(), "{bad}");
    }
}

#[test]
fn the_lead_defaults_to_the_librarys_and_takes_frames_or_measured() {
    use dbb_win::backdrop::{anim::settings::DEFAULT_LEAD, Lead};
    let lead = |line: &str| parse_str(line).unwrap().unwrap().mirror.lead();
    assert_eq!(lead(""), DEFAULT_LEAD);
    assert_eq!(DEFAULT_LEAD, Lead::Fixed { frames: 1.5 }, "the product path stays fixed");
    for (text, frames) in [("1.5", 1.5), ("0", 0.0), ("-1", -1.0), ("-2", -2.0)] {
        assert_eq!(lead(&format!("--anim-lead {text}")), Lead::Fixed { frames }, "{text}");
    }
    assert_eq!(
        lead("--anim-lead measured"),
        Lead::Measured { offset_ms: 0.0, seed_frames: MEASURED_SEED_FRAMES }
    );
    // The offset applies whichever side of the lead option it is on.
    for line in ["--anim-lead measured --anim-offset-ms -9.5", "--anim-offset-ms -9.5 --anim-lead measured"] {
        assert_eq!(lead(line), Lead::Measured { offset_ms: -9.5, seed_frames: -1.0 }, "{line}");
    }
    for bad in ["--anim-lead fast", "--anim-lead", "--anim-lead 99", "--anim-lead NaN", "--anim-offset-ms x", "--anim-offset-ms 1000"] {
        assert!(parse_str(bad).is_err(), "{bad}");
    }
}

#[test]
fn rejects_bad_input() {
    for bad in [
        "--gpu-path maybe",
        "--fps-cap fast",
        "--fullscreen-switch 1",
        "--source",
        "--hide never",
            "--source nope",
        "--bar side",
        "--scale 3",
        "--test fly",
        "--runs x",
        "--runs 0",
        "--steps 16",
        "--wat",
    ] {
        assert!(parse_str(bad).is_err(), "{bad}");
    }
    assert!(parse_str("--help").unwrap().is_none());
}

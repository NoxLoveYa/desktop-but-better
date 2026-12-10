use super::*;
use dbb_win::display::{Hdr, TargetId};

fn target(n: u32) -> TargetId {
    TargetId {
        adapter: (0, 0),
        id: n,
    }
}

fn display(n: u32, name: &str, hdr: Hdr, primary: bool) -> Monitor {
    Monitor {
        target: target(n),
        device: format!("\\\\.\\DISPLAY{n}"),
        monitor: n as isize,
        name: name.to_string(),
        path: format!("p{n}"),
        internal: false,
        primary,
        hdr,
    }
}

fn valid(modes: &[Topology]) -> Modes {
    let mut m = Modes::default();
    for t in modes {
        m.set(*t, true);
    }
    m
}

#[test]
fn the_pill_follows_the_hdr_state_and_a_write_in_flight() {
    assert_eq!(pill_of(Hdr::Unsupported, false), None);
    assert_eq!(pill_of(Hdr::Off, false), Some(Pill::Off));
    assert_eq!(pill_of(Hdr::On { active: true }, false), Some(Pill::On));
    assert_eq!(pill_of(Hdr::On { active: false }, false), Some(Pill::On));
    assert_eq!(pill_of(Hdr::Limited, false), Some(Pill::Limited));
    // A write in flight shows the state it is going to.
    assert_eq!(pill_of(Hdr::Off, true), Some(Pill::Switching { on: true }));
    assert_eq!(
        pill_of(Hdr::On { active: true }, true),
        Some(Pill::Switching { on: false })
    );
    assert_eq!(pill_of(Hdr::Unsupported, true), None);
    assert!(Pill::Off.clickable() && Pill::On.clickable());
    assert!(!Pill::Limited.clickable() && !Pill::Switching { on: true }.clickable());
}

#[test]
fn the_note_names_the_cause_in_the_order_of_the_spec() {
    assert_eq!(hdr_note(Hdr::Off, false, false), None);
    assert_eq!(hdr_note(Hdr::On { active: true }, false, false), None);
    assert_eq!(
        hdr_note(Hdr::On { active: false }, false, false),
        Some("Not active")
    );
    assert_eq!(
        hdr_note(Hdr::Limited, false, false),
        Some("HDR is limited by power settings")
    );
    assert_eq!(
        hdr_note(Hdr::Off, false, true),
        Some("Could not switch HDR"),
        "a failure first"
    );
    assert_eq!(hdr_note(Hdr::On { active: false }, true, false), None);
}

#[test]
fn a_brightness_state_becomes_a_slider_row() {
    assert_eq!(
        slider_of(Brightness::Level { percent: 130 }, None),
        Slider::Level(100)
    );
    assert_eq!(
        slider_of(Brightness::Checking { cached: Some(33) }, Some(70)),
        Slider::Busy {
            percent: 33,
            label: "Checking…"
        }
    );
    assert_eq!(
        slider_of(Brightness::Checking { cached: None }, None),
        Slider::Busy {
            percent: 50,
            label: "Checking…"
        }
    );
    assert_eq!(
        slider_of(Brightness::NotResponding, Some(64)),
        Slider::Busy {
            percent: 64,
            label: "No answer"
        }
    );
    assert_eq!(
        slider_of(Brightness::Unsupported, Some(64)),
        Slider::Unsupported
    );
    assert!(Slider::Level(1).has_track() && !Slider::Unsupported.has_track());
    assert_eq!(Slider::Unsupported.percent(), None);
}

#[test]
fn the_cache_fills_in_a_monitor_that_is_not_read_yet() {
    assert_eq!(
        merge(None, Some(40)),
        Brightness::Checking { cached: Some(40) }
    );
    assert_eq!(
        merge(Some(Brightness::Checking { cached: None }), Some(40)),
        Brightness::Checking { cached: Some(40) }
    );
    assert_eq!(
        merge(Some(Brightness::Level { percent: 10 }), Some(40)),
        Brightness::Level { percent: 10 }
    );
    assert_eq!(
        merge(Some(Brightness::Unsupported), None),
        Brightness::Unsupported
    );
}

#[test]
fn the_mode_rows_need_two_valid_modes_and_follow_the_pending_revert() {
    assert!(mode_rows(Some(Topology::Extend), Modes::default(), false).is_empty());
    assert!(mode_rows(Some(Topology::Extend), valid(&[Topology::Extend]), false).is_empty());
    let rows = mode_rows(
        Some(Topology::Clone),
        valid(&[Topology::Clone, Topology::Extend]),
        false,
    );
    let shown: Vec<_> = rows
        .iter()
        .map(|r| (r.label, r.current, r.enabled))
        .collect();
    assert_eq!(
        shown,
        [
            ("PC screen only", false, false),
            ("Duplicate", true, true),
            ("Extend", false, true),
            ("Second screen only", false, false),
        ]
    );
    let pending = mode_rows(
        Some(Topology::Clone),
        valid(&[Topology::Clone, Topology::Extend]),
        true,
    );
    assert!(pending.iter().all(|r| !r.enabled));
    assert!(pending[1].current, "the check stays");
    // The mode is unknown: no check.
    let unknown = mode_rows(None, valid(&[Topology::Clone, Topology::Extend]), false);
    assert!(unknown.iter().all(|r| !r.current));
}

#[test]
fn the_error_line_names_the_mode_and_the_code() {
    assert_eq!(
        mode_error_text(ModeFailure::Switch(Topology::Extend), Win32Error(1610)),
        "Windows could not switch to Extend (error 1610)"
    );
    assert_eq!(
        mode_error_text(ModeFailure::Switch(Topology::External), Win32Error(31)),
        "Windows could not switch to Second screen only (error 31)"
    );
    assert_eq!(
        mode_error_text(ModeFailure::Revert, Win32Error(1610)),
        "Windows could not restore the previous display mode (error 1610)"
    );
}

fn inputs<'a>(
    brightness: &'a [Brightness],
    shown: &'a [Option<u8>],
    switching: &'a [bool],
) -> Inputs<'a> {
    Inputs {
        brightness,
        shown,
        switching,
        hdr_failed: &[],
        modes: None,
        revert_pending: false,
        mode_error: None,
    }
}

#[test]
fn a_remote_session_or_no_display_builds_one_line() {
    let remote = Snapshot {
        displays: vec![display(1, "A", Hdr::Off, true)],
        topology: Some(Topology::Extend),
        remote: true,
    };
    let m = Model::build(&remote, &inputs(&[], &[], &[]));
    assert_eq!(m.intro, Some(REMOTE_LINE));
    assert!(m.displays.is_empty() && m.modes.is_empty() && m.mode_line.is_none());
    let none = Snapshot {
        displays: Vec::new(),
        topology: None,
        remote: false,
    };
    assert_eq!(
        Model::build(&none, &inputs(&[], &[], &[])).intro,
        Some(NONE_LINE)
    );
}

#[test]
fn one_row_per_display_with_its_pill_slider_and_note() {
    let snap = Snapshot {
        displays: vec![
            display(1, "Main", Hdr::On { active: false }, true),
            display(2, "Side", Hdr::Unsupported, false),
        ],
        topology: Some(Topology::Extend),
        remote: false,
    };
    let b = [Brightness::Level { percent: 61 }, Brightness::Unsupported];
    let m = Model::build(&snap, &inputs(&b, &[None, None], &[false, false]));
    assert_eq!(m.displays.len(), 2);
    let (a, c) = (&m.displays[0], &m.displays[1]);
    assert!(a.main && !c.main);
    assert_eq!(a.pill, Some(Pill::On));
    assert_eq!(a.note, Some("Not active"));
    assert_eq!(a.slider, Slider::Level(61));
    assert_eq!(c.pill, None);
    assert_eq!(c.slider, Slider::Unsupported);
    assert_eq!(m.intro, None);
}

#[test]
fn the_mode_line_is_the_pending_revert_or_the_last_failure() {
    let snap = Snapshot {
        displays: vec![display(1, "A", Hdr::Off, true)],
        topology: Some(Topology::Extend),
        remote: false,
    };
    let b = [Brightness::Level { percent: 5 }];
    let all = valid(&[Topology::Clone, Topology::Extend]);
    let mut i = inputs(&b, &[None], &[false]);
    i.modes = Some(all);
    i.mode_error = Some((ModeFailure::Switch(Topology::Clone), Win32Error(1610)));
    let m = Model::build(&snap, &i);
    assert_eq!(
        m.mode_line.as_deref(),
        Some("Windows could not switch to Duplicate (error 1610)")
    );
    i.revert_pending = true;
    assert_eq!(
        Model::build(&snap, &i).mode_line.as_deref(),
        Some(PENDING_LINE)
    );
    // No block, no line.
    i.modes = Some(valid(&[Topology::Extend]));
    assert_eq!(Model::build(&snap, &i).mode_line, None);
}

#[test]
fn only_the_first_displays_are_shown() {
    let snap = Snapshot {
        displays: (1..=7)
            .map(|n| display(n, &format!("D{n}"), Hdr::Off, n == 1))
            .collect(),
        topology: None,
        remote: false,
    };
    let m = Model::build(&snap, &inputs(&[], &[], &[]));
    assert_eq!(m.displays.len(), MAX_DISPLAYS);
    assert_eq!(
        m.displays[0].slider,
        Slider::Busy {
            percent: 50,
            label: "Checking…"
        },
        "a display with no brightness yet is being checked"
    );
}

#[test]
fn a_failed_hdr_write_marks_its_display_only() {
    let snap = Snapshot {
        displays: vec![
            display(1, "A", Hdr::Off, true),
            display(2, "B", Hdr::Off, false),
        ],
        topology: None,
        remote: false,
    };
    let failed = [target(2)];
    let mut i = inputs(&[], &[], &[]);
    i.hdr_failed = &failed;
    let m = Model::build(&snap, &i);
    assert_eq!(m.displays[0].note, None);
    assert_eq!(m.displays[1].note, Some(NOTE_FAILED));
}

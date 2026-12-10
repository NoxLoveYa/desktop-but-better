//! The special slots (stacks, Recycle Bin) in a laid-out dock: where a click lands and what can be dragged.

use super::*;
use crate::dock::input::{self, DragRule, Effect, State};
use crate::dock::items::{build, lead, with_start, with_trailing, Slot};
use dbb_config::{Pin, Stack};

/// `[Start] pinned-a pinned-b | running-c | stack bin`.
fn slots() -> Vec<Slot> {
    let pin = |p: &str| Pin {
        aumid: None,
        path: Some(p.into()),
        args: None,
        name: None,
    };
    let pins = [pin(r"C:\a.exe"), pin(r"C:\b.exe")];
    let apps = [crate::apps::AppInfo {
        id: crate::apps::AppId::from_path(r"c:\c.exe").unwrap(),
        windows: vec![crate::apps::WindowInfo {
            hwnd: 1,
            title: String::new(),
            monitor: String::new(),
            minimized: false,
            attention: false,
            foreground: false,
            opened: 1,
        }],
        foreground: false,
        attention: false,
        starting: false,
    }];
    with_trailing(
        with_start(build(&pins, &apps, true), true),
        &[Stack::of_known(dbb_config::KnownFolder::Downloads)],
        true,
    )
}

fn laid_out(slots: &[Slot]) -> (Vec<Kind>, Frame) {
    let kinds: Vec<Kind> = slots.iter().map(Slot::kind).collect();
    let mut f = Frame::default();
    frame_into(&mut f, &params(), &kinds, &[], 400.0, 0.0);
    (kinds, f)
}

#[test]
fn a_click_on_a_stack_or_the_bin_hits_its_slot_and_a_divider_hits_nothing() {
    let s = slots();
    let (kinds, f) = laid_out(&s);
    assert_eq!(
        s.len(),
        8,
        "start, 2 pins, divider, running, divider, stack, bin"
    );
    let centre = |i: usize| f.slots.left[i] + f.slots.width[i] / 2.0;
    for i in [0, 1, 2, 4, 6, 7] {
        assert_eq!(input::hit(&f, &kinds, centre(i)), Some(i), "slot {i}");
    }
    for i in [3, 5] {
        assert_eq!(input::hit(&f, &kinds, centre(i)), None, "divider {i}");
    }
    assert!(s[6].item().unwrap().special_action(false).is_some());
    assert!(s[7].item().unwrap().special_action(false).is_some());
    // Past the bin there is only the glass padding.
    assert_eq!(input::hit(&f, &kinds, f.glass.x + f.glass.w - 1.0), None);
}

#[test]
fn only_the_pinned_icons_drag_never_a_stack_or_the_bin() {
    let s = slots();
    let (kinds, f) = laid_out(&s);
    let rule = DragRule {
        threshold: 4,
        first: lead(&s),
        pinned: 2,
    };
    for (i, drags) in [
        (0, false),
        (1, true),
        (2, true),
        (4, false),
        (6, false),
        (7, false),
    ] {
        let mut st = State::default();
        let x = f.slots.left[i] + f.slots.width[i] / 2.0;
        let mut out = Vec::new();
        for (kind, dx) in [
            (input::Kind::Move, 0.0),
            (input::Kind::LeftDown, 0.0),
            (input::Kind::Move, 8.0),
        ] {
            let m = input::Mouse::new(kind, x + dx, 0.0);
            st.apply_with(m, input::hit(&f, &kinds, x), rule, &mut out);
        }
        assert_eq!(out.contains(&Effect::DragStart(i)), drags, "slot {i}");
    }
}

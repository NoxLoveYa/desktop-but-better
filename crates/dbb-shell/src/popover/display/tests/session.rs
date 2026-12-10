use super::*;
use crate::popover::display::model::REMOTE_LINE;

#[test]
fn opening_reads_every_display_validates_and_watches_the_colour_events() {
    let (mut p, w) = two_displays();
    assert!(log(&w).is_empty(), "building the popover touches no worker");
    p.opened();
    assert_eq!(
        log(&w),
        [
            "session true 2",
            "read Dell U2723QE",
            "read LG 27GL850",
            "validate",
            "watch 2"
        ]
    );
    p.closed(CloseReason::Content);
    assert_eq!(log(&w), ["session false 2"]);
    // A second close does nothing.
    p.closed(CloseReason::Dismissed);
    assert!(log(&w).is_empty());
}

#[test]
fn a_remote_session_shows_one_line_and_the_settings_row_and_starts_nothing() {
    let w = world(vec![display(1, "A", Hdr::Off)]);
    w.borrow_mut().remote = true;
    let mut p = popover_in(&w);
    assert_eq!(p.model.intro, Some(REMOTE_LINE));
    assert!(p.model.displays.is_empty() && p.model.modes.is_empty());
    assert_eq!(focus_order(&p.model), [Target::Settings]);
    p.opened();
    p.closed(CloseReason::Content);
    assert!(log(&w).is_empty(), "no worker starts");
    // The wheel does nothing; the settings row still opens the page.
    let (x, y) = screen(&p, p.layout.title);
    assert!(!p.event(Event::Wheel { x, y, delta: 120 }).redraw);
    assert!(click_layout(&mut p, |l| l.settings).close);
    assert_eq!(log(&w), ["settings"]);
}

#[test]
fn the_mode_block_is_hidden_until_two_modes_validate() {
    let w = world(vec![display(1, "Only", Hdr::Unsupported)]);
    let mut p = popover_in(&w);
    assert!(p.model.modes.is_empty() && p.layout.modes.is_empty());
    w.borrow_mut().modes = Some(modes(&[Topology::Internal]));
    assert!(!p.external_changed().redraw, "one mode is no choice");
    assert!(p.model.modes.is_empty());
    let before = p.layout.h;
    w.borrow_mut().modes = Some(modes(&[Topology::Internal, Topology::Extend]));
    assert!(p.external_changed().redraw);
    assert_eq!(p.model.modes.len(), 4);
    assert!(p.layout.h > before, "the popover grew and was placed again");
    assert_eq!(p.glass.bottom - p.glass.top, p.layout.h);
}

#[test]
fn the_current_mode_has_the_check_and_dimmed_rows_are_marked() {
    let (p, _) = two_displays();
    let labels: Vec<_> = p.model.modes.iter().map(|m| m.label).collect();
    assert_eq!(
        labels,
        [
            "PC screen only",
            "Duplicate",
            "Extend",
            "Second screen only"
        ]
    );
    let current: Vec<_> = p.model.modes.iter().map(|m| m.current).collect();
    assert_eq!(current, [false, false, true, false]);
}

#[test]
fn unsupported_and_failing_monitors_show_their_rows() {
    let w = world(vec![
        display(1, "A", Hdr::Unsupported),
        display(2, "B", Hdr::Unsupported),
        display(3, "C", Hdr::Unsupported),
    ]);
    {
        let mut w = w.borrow_mut();
        w.brightness[0].1 = Brightness::Unsupported;
        w.brightness[1].1 = Brightness::Checking { cached: None };
        w.brightness[2].1 = Brightness::NotResponding;
    }
    let mut p = popover_in(&w);
    assert_eq!(p.model.displays[0].slider, Slider::Unsupported);
    assert!(p.layout.displays[0].band.is_none());
    assert_eq!(
        p.model.displays[1].slider,
        Slider::Busy {
            percent: 50,
            label: "Checking…"
        }
    );
    assert_eq!(
        p.model.displays[2].slider,
        Slider::Busy {
            percent: 50,
            label: "No answer"
        }
    );
    // A dimmed slider takes no input.
    let (x, y) = screen(&p, p.layout.displays[1].row);
    p.event(Event::MouseDown {
        x,
        y,
        primary: true,
    });
    assert!(log(&w).is_empty() && p.dragging.is_none());
    // The monitor answers: the slider comes alive at its level.
    w.borrow_mut().brightness[1].1 = Brightness::Level { percent: 20 };
    p.external_changed();
    assert_eq!(p.model.displays[1].slider, Slider::Level(20));
}

#[test]
fn a_monitor_that_stops_answering_keeps_the_level_the_user_put_there() {
    let (mut p, w) = two_displays();
    let (x, y) = at_slider(&p, 0, 70);
    p.event(Event::MouseDown {
        x,
        y,
        primary: true,
    });
    p.event(Event::MouseUp {
        x,
        y,
        primary: true,
    });
    w.borrow_mut().brightness[0].1 = Brightness::NotResponding;
    p.external_changed();
    assert_eq!(
        p.model.displays[0].slider,
        Slider::Busy {
            percent: 70,
            label: "No answer"
        }
    );
}

fn at_slider(p: &Display, i: usize, percent: i32) -> (i32, i32) {
    let t = p.layout.displays[i].track;
    (p.glass.left + t.x + t.w * percent / 100, p.glass.top + t.y)
}

#[test]
fn the_bars_own_monitor_comes_first() {
    let mut list = vec![
        display(1, "Main", Hdr::Off),
        display(2, "Other", Hdr::Off),
        display(3, "Third", Hdr::Off),
    ];
    model::bar_first(&mut list, Some(0x20));
    let names: Vec<_> = list.iter().map(|d| d.name.as_str()).collect();
    assert_eq!(names, ["Other", "Main", "Third"]);
    // No bar, or one that is no display: the order stays.
    model::bar_first(&mut list, None);
    model::bar_first(&mut list, Some(0x99));
    assert_eq!(list[0].name, "Other");
}

#[test]
fn a_hdr_failure_and_a_mode_failure_show_once() {
    let (mut p, w) = two_displays();
    let target = p.displays[0].target;
    w.borrow_mut().news = News {
        mode_error: Some((ModeFailure::Switch(Topology::Extend), Win32Error(1610))),
        hdr_failed: vec![target],
    };
    assert!(p.external_changed().redraw);
    assert_eq!(p.model.displays[0].note, Some(model::NOTE_FAILED));
    assert_eq!(
        p.model.mode_line.as_deref(),
        Some("Windows could not switch to Extend (error 1610)")
    );
    // A new switch attempt clears the HDR note.
    let pill = p.layout.displays[0].pill.unwrap();
    click(&mut p, pill);
    assert_eq!(p.model.displays[0].note, None);
}

#[test]
fn a_display_change_while_open_reads_the_new_displays() {
    let (mut p, w) = two_displays();
    p.opened();
    log(&w);
    w.borrow_mut().displays.push(display(3, "Third", Hdr::Off));
    w.borrow_mut()
        .brightness
        .push(("path-3".into(), Brightness::Level { percent: 10 }));
    w.borrow_mut().stale = true;
    assert!(p.external_changed().redraw);
    assert_eq!(p.model.displays.len(), 3);
    assert_eq!(
        log(&w),
        [
            "session true 3",
            "read Dell U2723QE",
            "read LG 27GL850",
            "read Third",
            "validate",
            "watch 3"
        ]
    );
    // More displays than the popover fits are left out.
    for n in 4..=6 {
        w.borrow_mut().displays.push(display(n, "More", Hdr::Off));
    }
    w.borrow_mut().stale = true;
    p.external_changed();
    assert_eq!(p.model.displays.len(), model::MAX_DISPLAYS);
}

#[test]
fn a_display_change_while_open_starts_the_ended_ddc_workers_again() {
    let (mut p, w) = two_displays();
    p.opened();
    log(&w);
    // An HDR toggle: the same monitors, but the app ended every DDC worker.
    w.borrow_mut().display_change();
    assert!(p.external_changed().redraw);
    assert_eq!(log(&w), ["read Dell U2723QE", "read LG 27GL850"]);
    assert!(
        matches!(p.model.displays[0].slider, Slider::Busy { .. }),
        "the rows wait for the new workers"
    );
    // The workers answered and posted: the sliders are alive again, and nothing is read twice.
    assert!(p.external_changed().redraw);
    assert_eq!(p.model.displays[0].slider, Slider::Level(50));
    assert_eq!(p.model.displays[1].slider, Slider::Level(50));
    assert!(log(&w).is_empty());
    // A write reaches a worker now.
    assert!(p.set_level(0, 70));
    assert_eq!(log(&w), ["write Dell U2723QE 70"]);
}

#[test]
fn a_display_change_that_ended_the_workers_reads_them_even_when_the_rows_looked_the_same() {
    // The rows were still checking when the workers ended: the model does not change, the read must still happen.
    let w = world(vec![display(1, "A", Hdr::Off)]);
    w.borrow_mut().brightness[0].1 = Brightness::Checking { cached: None };
    let mut p = popover_in(&w);
    p.opened();
    log(&w);
    w.borrow_mut().display_change();
    assert!(!p.external_changed().redraw);
    assert_eq!(log(&w), ["read A"]);
    assert_eq!(p.external_changed(), Reply::IDLE);
    assert!(log(&w).is_empty());
}

#[test]
fn a_closed_popover_reads_no_worker_on_a_display_change() {
    let (mut p, w) = two_displays();
    w.borrow_mut().display_change();
    p.external_changed();
    assert!(log(&w).is_empty(), "no session: no worker is started");
}

#[test]
fn a_brightness_notification_takes_no_new_snapshot() {
    let (mut p, w) = two_displays();
    p.opened();
    assert_eq!(w.borrow().snapshots, 1, "the open takes one");
    for percent in [20, 30, 40] {
        w.borrow_mut().brightness[0].1 = Brightness::Level { percent };
        assert!(p.external_changed().redraw);
        assert_eq!(p.model.displays[0].slider, Slider::Level(percent));
    }
    // The outcomes of the worker (an HDR failure, a mode error) fold into the model only.
    let target = p.displays[0].target;
    w.borrow_mut().news = News {
        mode_error: None,
        hdr_failed: vec![target],
    };
    assert!(p.external_changed().redraw);
    assert_eq!(w.borrow().snapshots, 1);
    // A display change, a colour event or an HDR outcome: one new snapshot, for that read only.
    w.borrow_mut().stale = true;
    p.external_changed();
    assert_eq!(w.borrow().snapshots, 2);
    p.external_changed();
    assert_eq!(w.borrow().snapshots, 2);
}

#[test]
fn a_stale_snapshot_during_a_drag_waits_for_the_release() {
    let (mut p, w) = two_displays();
    let (x, y) = at_slider(&p, 0, 80);
    p.event(Event::MouseDown {
        x,
        y,
        primary: true,
    });
    w.borrow_mut().stale = true;
    assert_eq!(p.external_changed(), Reply::IDLE);
    assert_eq!(
        w.borrow().snapshots,
        1,
        "not looked at while the thumb is held"
    );
    p.event(Event::MouseUp {
        x,
        y,
        primary: true,
    });
    p.external_changed();
    assert_eq!(
        w.borrow().snapshots,
        2,
        "the flag was kept for the next read"
    );
}

#[test]
fn a_display_change_during_a_drag_is_read_when_the_button_is_released() {
    let (mut p, w) = two_displays();
    p.opened();
    let (x, y) = at_slider(&p, 0, 80);
    p.event(Event::MouseDown {
        x,
        y,
        primary: true,
    });
    log(&w);
    // The change ended the DDC workers while the thumb was held: the news is skipped, not read.
    w.borrow_mut().display_change();
    assert_eq!(p.external_changed(), Reply::IDLE);
    assert!(log(&w).is_empty());
    p.event(Event::MouseUp {
        x,
        y,
        primary: true,
    });
    assert_eq!(log(&w), ["read Dell U2723QE", "read LG 27GL850"]);
    // A drag nobody interrupted reads nothing at its end, and a lost capture ends a drag the same way.
    p.event(Event::MouseDown {
        x,
        y,
        primary: true,
    });
    log(&w);
    p.event(Event::MouseUp {
        x,
        y,
        primary: true,
    });
    assert!(log(&w).is_empty());
    p.event(Event::MouseDown {
        x,
        y,
        primary: true,
    });
    log(&w);
    w.borrow_mut().display_change();
    p.external_changed();
    p.event(Event::CaptureLost);
    assert_eq!(p.dragging, None);
    assert_eq!(log(&w), ["read Dell U2723QE", "read LG 27GL850"]);
}

#[test]
fn the_popover_expects_the_changes_its_own_hdr_write_causes() {
    let (mut p, w) = two_displays();
    assert!(!p.expects_system_change(None));
    w.borrow_mut().expects = true;
    assert!(p.expects_system_change(None));
    assert!(p.expects_system_change(Some(144)));
}

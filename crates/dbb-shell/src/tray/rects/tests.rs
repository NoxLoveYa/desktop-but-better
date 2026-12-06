use super::*;
use dbb_win::tray::rect::Op;

fn r(left: i32, top: i32, right: i32, bottom: i32) -> Rect {
    Rect {
        left,
        top,
        right,
        bottom,
    }
}

fn id(hwnd: isize, uid: u32, rect: Option<Rect>) -> Slot {
    Slot {
        key: IconKey::Id { hwnd, uid },
        hwnd,
        uid,
        rect,
    }
}

fn who(hwnd: u32, uid: u32) -> Request {
    Request {
        op: Op::Position,
        hwnd,
        uid,
        guid: [0; 16],
    }
}

#[test]
fn an_icon_is_found_by_window_and_id_and_an_unknown_one_is_not() {
    let mut rects = Rects::default();
    rects.publish(
        "A",
        vec![id(0x10, 1, Some(r(2000, 0, 2040, 48))), id(0x20, 2, None)],
        Some(r(2500, 0, 2540, 48)),
    );
    assert_eq!(rects.find(&who(0x10, 1)), Some(r(2000, 0, 2040, 48)));
    assert_eq!(rects.find(&who(0x10, 2)), None, "same window, other id");
    assert_eq!(rects.find(&who(0x99, 1)), None, "not in the list");
    assert_eq!(
        rects.find(&who(0, 0)),
        None,
        "no window and no GUID names nothing"
    );
}

#[test]
fn a_handle_is_compared_by_its_low_32_bits_as_shell32_sends_it() {
    let mut rects = Rects::default();
    rects.publish(
        "A",
        vec![id(0x7FF6_0000_1234, 1, Some(r(1, 2, 3, 4)))],
        None,
    );
    assert_eq!(rects.find(&who(0x0000_1234, 1)), Some(r(1, 2, 3, 4)));
    assert_eq!(rects.find(&who(0x6000_1234, 1)), None);
}

#[test]
fn an_icon_with_a_guid_is_found_by_it_and_by_its_window() {
    let guid = *b"fedcba9876543210";
    let slot = Slot {
        key: IconKey::Guid(guid),
        hwnd: 0x30,
        uid: 5,
        rect: Some(r(10, 0, 50, 48)),
    };
    let mut rects = Rects::default();
    rects.publish("A", vec![slot], None);
    let by_guid = Request { guid, ..who(0, 0) };
    assert_eq!(rects.find(&by_guid), Some(r(10, 0, 50, 48)));
    assert_eq!(rects.find(&who(0x30, 5)), Some(r(10, 0, 50, 48)));
    let other = Request {
        guid: *b"0000000000000000",
        ..who(0, 0)
    };
    assert_eq!(rects.find(&other), None);
}

#[test]
fn the_bar_of_the_last_click_answers_first() {
    let mut rects = Rects::default();
    // Monitor "A" is left of the primary: negative x. Both bars draw the icon.
    rects.publish("A", vec![id(0x10, 1, Some(r(-2400, 0, -2360, 48)))], None);
    rects.publish("B", vec![id(0x10, 1, Some(r(2400, 0, 2440, 48)))], None);
    assert_eq!(
        rects.find(&who(0x10, 1)),
        Some(r(-2400, 0, -2360, 48)),
        "no click yet: the first bar"
    );
    rects.prefer("B");
    assert_eq!(rects.find(&who(0x10, 1)), Some(r(2400, 0, 2440, 48)));
    rects.prefer("A");
    assert_eq!(rects.find(&who(0x10, 1)), Some(r(-2400, 0, -2360, 48)));
    rects.forget("A");
    assert_eq!(
        rects.find(&who(0x10, 1)),
        Some(r(2400, 0, 2440, 48)),
        "the bar went away"
    );
}

#[test]
fn a_bar_that_does_not_draw_the_icon_leaves_it_to_one_that_does() {
    let mut rects = Rects::default();
    rects.publish("A", vec![id(0x10, 1, None)], Some(r(-100, 0, -60, 48)));
    rects.publish(
        "B",
        vec![id(0x10, 1, Some(r(2400, 0, 2440, 48)))],
        Some(r(2500, 0, 2540, 48)),
    );
    rects.prefer("A");
    assert_eq!(rects.find(&who(0x10, 1)), Some(r(2400, 0, 2440, 48)));
}

#[test]
fn an_icon_that_no_bar_draws_answers_with_the_chevron() {
    let mut rects = Rects::default();
    rects.publish("A", vec![id(0x10, 1, None)], None);
    rects.publish("B", vec![id(0x10, 1, None)], Some(r(2500, 0, 2540, 48)));
    assert_eq!(rects.find(&who(0x10, 1)), Some(r(2500, 0, 2540, 48)));
    rects.prefer("A");
    rects.publish("A", vec![id(0x10, 1, None)], Some(r(-60, 0, -20, 48)));
    assert_eq!(
        rects.find(&who(0x10, 1)),
        Some(r(-60, 0, -20, 48)),
        "the clicked bar's chevron"
    );
    rects.forget("A");
    rects.forget("B");
    assert_eq!(rects.find(&who(0x10, 1)), None, "no bar, nothing to say");
}

#[test]
fn the_reply_is_the_wire_encoding_of_the_slot() {
    use dbb_win::tray::rect::build_request;
    let _g = TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    publish("T", vec![id(0x40, 3, Some(r(-2400, 0, -2360, 48)))], None);
    let pos = answer(&build_request(2, 0x40, 3, [0; 16])).expect("known icon");
    let size = answer(&build_request(1, 0x40, 3, [0; 16])).expect("known icon");
    assert_eq!(pos, (-2400i32 as u16 as u32) as isize, "left -2400, top 0");
    assert_eq!(size, ((48u32 << 16) | 40) as isize);
    assert_eq!(
        answer(&build_request(2, 0x41, 3, [0; 16])),
        None,
        "another icon: explorer is asked"
    );
    assert_eq!(answer(&[1, 2, 3]), None, "not our layout");
    forget("T");
}

fn place(monitor: Rect) -> Place {
    Place {
        strip: Rect {
            bottom: monitor.top + 37,
            ..monitor
        },
        monitor,
    }
}

#[test]
fn the_taskbar_is_the_bar_of_the_last_click_else_the_primary_monitors_else_any() {
    let mut rects = Rects::default();
    assert_eq!(rects.taskbar_place(), None, "no bar published a place");
    // "A" is left of the primary monitor "B" (the primary's corner is the origin of the screen).
    let (a, b) = (place(r(-2560, 0, 0, 1440)), place(r(0, 0, 2560, 1440)));
    rects.publish_place("A", a);
    assert_eq!(rects.taskbar_place(), Some(a), "the only bar");
    rects.publish_place("B", b);
    assert_eq!(
        rects.taskbar_place(),
        Some(b),
        "no click yet: the primary monitor's"
    );
    rects.prefer("A");
    assert_eq!(rects.taskbar_place(), Some(a), "the click was on A");
    rects.prefer("B");
    assert_eq!(rects.taskbar_place(), Some(b));
    rects.forget("B");
    assert_eq!(
        rects.taskbar_place(),
        Some(a),
        "the bar of the click went away"
    );
}

#[test]
fn a_bar_that_is_not_laid_out_has_no_place_to_report_and_publishing_icons_keeps_it() {
    let mut rects = Rects::default();
    rects.publish("A", vec![id(0x10, 1, None)], None);
    assert_eq!(
        rects.taskbar_place(),
        None,
        "icons without a place of the bar"
    );
    let a = place(r(0, 0, 1920, 1080));
    rects.publish_place("A", a);
    rects.publish("A", vec![id(0x10, 1, Some(r(1, 2, 3, 4)))], None);
    assert_eq!(
        rects.taskbar_place(),
        Some(a),
        "the icons changed, the bar did not"
    );
    assert_eq!(rects.find(&who(0x10, 1)), Some(r(1, 2, 3, 4)));
}

/// The shared registry belongs to one test at a time.
static TEST_LOCK: Mutex<()> = Mutex::new(());

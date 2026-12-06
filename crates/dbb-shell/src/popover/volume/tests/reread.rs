use super::*;

#[test]
fn hover_marks_a_control_and_leaving_clears_it() {
    let mut v = popover(0.4, false);
    let (x, y) = screen(&v, v.layout.mute);
    assert!(v.event(Event::MouseMove { x, y }).redraw);
    assert_eq!(v.hover, Some(Target::Mute));
    assert!(
        !v.event(Event::MouseMove { x, y }).redraw,
        "the same control again"
    );
    assert!(
        v.event(Event::MouseMove {
            x: v.glass.left + 1,
            y: v.glass.top + 1
        })
        .redraw
    );
    assert_eq!(v.hover, None);
}

#[test]
fn a_change_outside_is_read_and_drawn() {
    let mut v = popover(0.4, false);
    assert_eq!(v.external_changed(), Reply::IDLE, "nothing changed");
    system(0.8, true, &[("Speakers", true), ("Headphones", false)]);
    let size = (v.layout.w, v.layout.h);
    let r = v.external_changed();
    assert!(r.redraw && !r.close);
    assert_eq!((v.state.percent(), v.state.muted), (80, true));
    assert_eq!(
        (v.layout.w, v.layout.h),
        size,
        "the same devices: the same size"
    );
}

#[test]
fn a_drag_ignores_the_echo_of_its_own_changes() {
    let mut v = popover(0.4, false);
    let (x, y) = at_track(&v, 75);
    v.event(Event::MouseDown {
        x,
        y,
        primary: true,
    });
    system(0.2, false, &[("Speakers", true)]);
    assert_eq!(v.external_changed(), Reply::IDLE);
    assert_eq!(v.state.percent(), 75);
}

#[test]
fn a_device_that_comes_or_goes_changes_the_size() {
    let mut v = popover(0.4, false);
    let before = v.layout.h;
    system(
        0.4,
        false,
        &[
            ("Speakers", true),
            ("Headphones", false),
            ("A much longer USB headset name", false),
        ],
    );
    let r = v.external_changed();
    assert!(r.redraw);
    assert_eq!(v.layout.devices.len(), 3);
    assert_eq!(v.layout.h, before + style::ROW_H);
    assert_eq!(
        (v.glass.width(), v.glass.height()),
        (v.layout.w, v.layout.h),
        "placed again at the new size"
    );
    assert_eq!(v.glass.top, 32 + style::ANCHOR_GAP);
}

#[test]
fn the_last_output_device_going_away_closes_the_popover() {
    let mut v = popover(0.4, false);
    SYSTEM.with(|s| *s.borrow_mut() = State::default());
    assert!(v.external_changed().close);
}

#[test]
fn only_the_first_devices_are_shown() {
    let names: Vec<String> = (0..12).map(|i| format!("Device {i}")).collect();
    let devices: Vec<(&str, bool)> = names.iter().map(|n| (n.as_str(), false)).collect();
    system(0.4, false, &devices);
    let anchor = Anchor::Below(Rect {
        left: 1700,
        top: 5,
        right: 1730,
        bottom: 32,
    });
    let v = Volume::with(
        anchor,
        work(),
        96,
        Hooks {
            read,
            set_volume,
            set_muted,
            open_settings,
        },
        fixed_measure,
    );
    assert_eq!(v.state.devices.len(), MAX_DEVICES);
    assert_eq!(v.layout.devices.len(), MAX_DEVICES);
}

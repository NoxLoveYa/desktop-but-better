use super::*;

#[test]
fn a_left_click_sends_the_version_s_events_and_closes_the_popover() {
    let mut t = popover(three());
    let r = click(&mut t, 0, true);
    assert!(r.close);
    let d = sent();
    assert_eq!(d.len(), 1);
    assert_eq!(d[0].events, [WM_LBUTTONDOWN, WM_LBUTTONUP]);
    assert_eq!(
        d[0].messages(),
        [
            (0x401, 1, WM_LBUTTONDOWN as isize),
            (0x401, 1, WM_LBUTTONUP as isize)
        ]
    );
    let mut t = popover(three());
    click(&mut t, 1, true);
    // Version 4: the mouse messages (version 4 encoding), then the documented event.
    let d = sent();
    assert_eq!(d[0].events, [WM_LBUTTONDOWN, WM_LBUTTONUP, NIN_SELECT]);
    let ids: Vec<(isize, isize)> = d[0]
        .messages()
        .iter()
        .map(|(_, _, lp)| (lp & 0xFFFF, (lp >> 16) & 0xFFFF))
        .collect();
    assert_eq!(
        ids,
        [
            (WM_LBUTTONDOWN as isize, 2),
            (WM_LBUTTONUP as isize, 2),
            (NIN_SELECT as isize, 2)
        ],
        "every event carries the id"
    );
}

#[test]
fn a_right_click_sends_the_button_events_or_the_context_menu_event() {
    let mut t = popover(three());
    assert!(click(&mut t, 0, false).close);
    assert_eq!(sent()[0].events, [WM_RBUTTONDOWN, WM_RBUTTONUP]);
    let mut t = popover(three());
    click(&mut t, 2, false);
    let d = sent();
    assert_eq!(d[0].events, [WM_RBUTTONDOWN, WM_RBUTTONUP, WM_CONTEXTMENU]);
    let (_, wp, lp) = d[0].messages()[2];
    assert_eq!(
        (lp & 0xFFFF, (lp >> 16) & 0xFFFF),
        (WM_CONTEXTMENU as isize, 3),
        "event and id"
    );
    assert_eq!(
        (wp & 0xFFFF) as u16 as i16 as i32,
        d[0].anchor.0,
        "the anchor is negative on this monitor and survives the packing"
    );
}

#[test]
fn a_click_posts_from_the_close_after_the_host_was_told_not_to_give_the_foreground_back() {
    let mut t = popover(three());
    assert!(!t.gives_foreground(), "nothing was picked");
    let (x, y) = at(&t, 1);
    t.event(Event::MouseDown {
        x,
        y,
        primary: false,
    });
    let r = t.event(Event::MouseUp {
        x,
        y,
        primary: false,
    });
    // The pick asks the host to close and not to restore the foreground; nothing is posted yet.
    assert!(r.close);
    assert!(
        t.gives_foreground(),
        "the app opens its menu: the host must not hand the foreground back"
    );
    assert!(
        sent().is_empty(),
        "the callbacks wait for the close: grant and posts come after it"
    );
    t.closed(CloseReason::Content);
    let d = sent();
    assert_eq!(
        (d.len(), d[0].events.clone()),
        (1, vec![WM_RBUTTONDOWN, WM_RBUTTONUP, WM_CONTEXTMENU])
    );
    assert!(
        d[0].wants_foreground() && d[0].pid == 4002,
        "so the delivery grants the app's process first"
    );
    assert!(!t.gives_foreground(), "once posted there is nothing left");
    // Closing again (or for another reason) posts nothing twice.
    t.closed(CloseReason::Dismissed);
    assert!(sent().is_empty());
    // A popover dismissed without a pick gives the foreground back as it always did.
    assert!(!popover(three()).gives_foreground());
}

#[test]
fn a_second_left_click_on_the_same_icon_within_the_double_click_time_is_a_double_click() {
    let mut t = popover(three());
    click(&mut t, 0, true);
    assert_eq!(sent()[0].events, [WM_LBUTTONDOWN, WM_LBUTTONUP]);
    CLOCK.with(|c| c.set(10_300));
    click(&mut t, 0, true);
    assert_eq!(sent()[0].events, [WM_LBUTTONDBLCLK, WM_LBUTTONUP]);
    // Too late, or another icon, or the other button: a single click.
    CLOCK.with(|c| c.set(10_300 + 600));
    click(&mut t, 0, true);
    assert_eq!(sent()[0].events, [WM_LBUTTONDOWN, WM_LBUTTONUP]);
    CLOCK.with(|c| c.set(10_900 + 100));
    click(&mut t, 1, true);
    assert_eq!(sent()[0].events, [WM_LBUTTONDOWN, WM_LBUTTONUP, NIN_SELECT]);
    // A version 4 icon gets the double click message too, and `NIN_SELECT` once per double click (the first click sent it).
    CLOCK.with(|c| c.set(11_000 + 100));
    click(&mut t, 1, true);
    assert_eq!(sent()[0].events, [WM_LBUTTONDBLCLK, WM_LBUTTONUP]);
    // The clock wrapping around is no double click.
    let mut w = popover(three());
    CLOCK.with(|c| c.set(u32::MAX - 100));
    click(&mut w, 0, true);
    sent();
    CLOCK.with(|c| c.set(50));
    click(&mut w, 0, true);
    assert_eq!(
        sent()[0].events,
        [WM_LBUTTONDBLCLK, WM_LBUTTONUP],
        "151 ms apart across the wrap"
    );
    let mut right = popover(three());
    click(&mut right, 0, true);
    sent();
    click(&mut right, 0, false);
    assert_eq!(sent()[0].events, [WM_RBUTTONDOWN, WM_RBUTTONUP]);
}

#[test]
fn a_press_alone_a_release_elsewhere_or_with_another_button_is_not_a_click() {
    let mut t = popover(three());
    let (x, y) = at(&t, 0);
    assert!(
        t.event(Event::MouseDown {
            x,
            y,
            primary: true
        })
        .redraw
    );
    assert!(sent().is_empty(), "the click is the release");
    let (x1, y1) = at(&t, 1);
    let r = t.event(Event::MouseUp {
        x: x1,
        y: y1,
        primary: true,
    });
    assert!(
        !r.close && r.redraw,
        "released on another icon: the plate goes back"
    );
    t.event(Event::MouseDown {
        x,
        y,
        primary: true,
    });
    assert!(
        !t.event(Event::MouseUp {
            x,
            y,
            primary: false
        })
        .close,
        "the other button's release"
    );
    assert!(
        !t.event(Event::MouseUp {
            x,
            y,
            primary: true
        })
        .close,
        "a release with no press"
    );
    assert!(sent().is_empty());
    t.event(Event::MouseDown {
        x,
        y,
        primary: true,
    });
    assert!(t.event(Event::CaptureLost).redraw && t.pressed.is_none());
    assert!(!t.event(Event::CaptureLost).redraw);
}

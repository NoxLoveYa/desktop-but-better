use super::*;

#[test]
fn it_opens_centred_under_its_anchor_inside_the_work_area_of_its_monitor() {
    let mut t = popover(three());
    let plans = t.plan();
    assert_eq!((plans.len(), plans[0].glass), (1, t.glass));
    assert_eq!(
        (t.glass.width(), t.glass.height()),
        (t.layout.w, t.layout.h)
    );
    assert!(
        t.glass.left >= work().left && t.glass.right <= work().right,
        "on the monitor left of the primary: {:?}",
        t.glass
    );
    assert_eq!(t.glass.top, 32 + style::ANCHOR_GAP);
    assert_eq!(t.max_levels(), 1);
    assert_eq!(t.id(), "tray");
    // Centred on the chevron when there is room.
    let wide = Tray::with(
        Anchor::BelowCentred(Rect {
            left: -1000,
            top: 5,
            right: -970,
            bottom: 32,
        }),
        work(),
        96,
        hooks(),
        fixed_measure,
    );
    assert_eq!(wide.glass.left + wide.glass.right, -1000 + -970);
}

#[test]
fn entering_an_icon_sends_one_mouse_move_with_the_screen_point_of_the_icon() {
    let mut t = popover(three());
    let (x, y) = at(&t, 0);
    let r = t.event(Event::MouseMove { x, y });
    assert!(r.redraw);
    assert_eq!(
        r.timer,
        TimerRequest::Cancel,
        "a version 0 icon has no pop-up"
    );
    let d = sent();
    assert_eq!(d.len(), 1);
    assert_eq!(
        (d[0].hwnd, d[0].pid, d[0].events.clone(), d[0].anchor),
        (0x101, 4001, vec![WM_MOUSEMOVE], (x, y))
    );
    assert!(
        x < 0,
        "a negative screen coordinate stays negative: the encoding handles it"
    );
    // The same icon again: nothing is sent.
    assert_eq!(t.event(Event::MouseMove { x: x + 1, y }), Reply::IDLE);
    assert!(sent().is_empty());
    assert_eq!(t.header_text(), "App 1 \u{b7} second line");
}

#[test]
fn a_version_4_icon_that_draws_its_own_tip_gets_a_dwell_timer_then_popup_open_and_popup_close() {
    let mut t = popover(three());
    let (x, y) = at(&t, 1);
    let r = t.event(Event::MouseMove { x, y });
    assert_eq!(r.timer, TimerRequest::Arm(HOVER_DWELL_MS));
    assert_eq!(sent()[0].events, [WM_MOUSEMOVE]);
    t.event(Event::Timer);
    let d = sent();
    assert_eq!(
        (d.len(), d[0].events.clone(), d[0].version),
        (1, vec![NIN_POPUPOPEN], 4)
    );
    // The timer again does not send it twice.
    t.event(Event::Timer);
    assert!(sent().is_empty());
    // Leaving the icon takes the pop-up down.
    let off = t.event(Event::MouseMove {
        x: t.glass.left + 1,
        y: t.glass.top + 1,
    });
    assert_eq!(off.timer, TimerRequest::Cancel);
    let d = sent();
    assert_eq!(
        (d.len(), d[0].events.clone(), d[0].uid),
        (1, vec![NIN_POPUPCLOSE], 2)
    );
}

#[test]
fn a_version_4_icon_with_the_standard_tooltip_or_an_older_one_never_gets_popup_events() {
    let mut t = popover(three());
    for i in [0usize, 2] {
        let (x, y) = at(&t, i);
        let r = t.event(Event::MouseMove { x, y });
        assert_eq!(r.timer, TimerRequest::Cancel, "icon {i}");
        t.event(Event::Timer);
    }
    let events: Vec<u32> = sent().into_iter().flat_map(|d| d.events).collect();
    assert_eq!(events, [WM_MOUSEMOVE, WM_MOUSEMOVE]);
}

#[test]
fn closing_the_popover_takes_down_a_popup_that_is_open() {
    let mut t = popover(three());
    let (x, y) = at(&t, 1);
    t.event(Event::MouseMove { x, y });
    t.event(Event::Timer);
    sent();
    t.closed(CloseReason::Dismissed);
    assert_eq!(
        sent().iter().map(|d| d.events.clone()).collect::<Vec<_>>(),
        [vec![NIN_POPUPCLOSE]]
    );
    t.closed(CloseReason::Dismissed);
    assert!(sent().is_empty(), "once");
}

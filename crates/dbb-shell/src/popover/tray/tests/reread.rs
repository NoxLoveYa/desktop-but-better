use super::*;

#[test]
fn the_icon_under_the_pointer_or_focus_decides_the_header_text() {
    let mut t = popover(three());
    assert_eq!(t.header_text(), HEADER_HINT);
    t.event(Event::Key(VK_TAB));
    assert_eq!(t.header_text(), tip_line(&t.icons[0].tip));
    assert_eq!(tip_line("  Volume\r\n  Muted \n\n"), "Volume \u{b7} Muted");
    assert_eq!(tip_line(""), UNTITLED);
    assert_eq!(tip_line("   \n "), UNTITLED);
}

#[test]
fn a_change_outside_is_read_the_size_follows_and_the_hover_follows_its_icon() {
    let mut t = popover(three());
    assert_eq!(t.external_changed(), Reply::IDLE, "nothing changed");
    let (x, y) = at(&t, 1);
    t.event(Event::MouseMove { x, y });
    sent();
    let size = (t.layout.w, t.layout.h);
    // The first icon went away: the hovered one is the first now.
    ICONS.with(|i| {
        i.borrow_mut().remove(0);
    });
    let r = t.external_changed();
    assert!(r.redraw && !r.close);
    assert_eq!((t.icons.len(), t.hover), (2, Some(0)));
    assert_eq!(
        (t.layout.w, t.layout.h),
        size,
        "two icons fit the same grid"
    );
    // Many more: the glass grows and is placed again.
    ICONS.with(|i| *i.borrow_mut() = (1..=20).map(|u| view(u, 0, false)).collect());
    assert!(t.external_changed().redraw);
    assert!(t.layout.h > size.1);
    assert_eq!(
        (t.glass.width(), t.glass.height()),
        (t.layout.w, t.layout.h)
    );
    assert_eq!(t.glass.top, 32 + style::ANCHOR_GAP);
    // A tip that changed redraws; the same list does not.
    ICONS.with(|i| i.borrow_mut()[0].tip = "new tip".into());
    assert!(t.external_changed().redraw);
    assert_eq!(t.external_changed(), Reply::IDLE);
}

#[test]
fn the_popover_closes_when_the_last_icon_goes_or_the_host_is_turned_off() {
    let mut t = popover(three());
    ICONS.with(|i| i.borrow_mut().clear());
    assert!(t.external_changed().close);
    let mut t = popover(three());
    ENABLED.with(|e| e.set(false));
    assert!(t.external_changed().close, "top_bar.tray went off");
}

#[test]
fn a_pinned_popover_stays_open_when_an_icon_is_clicked_and_the_app_is_still_told() {
    let t = popover(three());
    let pin_at = {
        let [x, y] = t.layout.pin.centre();
        (t.glass.left + x as i32, t.glass.top + y as i32)
    };
    let icon_at = at(&t, 0);
    let mut p = super::super::super::pin::Pin::new(t, false);
    p.event(Event::MouseDown {
        x: pin_at.0,
        y: pin_at.1,
        primary: true,
    });
    p.event(Event::MouseUp {
        x: pin_at.0,
        y: pin_at.1,
        primary: true,
    });
    assert_eq!(p.take_pin_request(), Some(true));
    assert!(sent().is_empty(), "the pin is not an icon");
    p.event(Event::MouseDown {
        x: icon_at.0,
        y: icon_at.1,
        primary: true,
    });
    let r = p.event(Event::MouseUp {
        x: icon_at.0,
        y: icon_at.1,
        primary: true,
    });
    assert!(!r.close, "pinned: a pick leaves the popover open");
    assert_eq!(sent()[0].events, [WM_LBUTTONDOWN, WM_LBUTTONUP]);
    // The last icon going away still closes it.
    ICONS.with(|i| i.borrow_mut().clear());
    assert!(p.external_changed().close);
}

#[test]
fn an_icon_without_a_picture_is_still_an_icon_and_a_dead_pointer_position_is_none() {
    let mut v = view(1, 0, false);
    v.image = None;
    let mut t = popover(vec![v]);
    assert_eq!(t.layout.cells.len(), 1);
    let (x, y) = at(&t, 0);
    t.event(Event::MouseMove { x, y });
    assert_eq!(sent().len(), 1);
    // The pointer leaving the popover altogether (the host reports a far point).
    let r = t.event(Event::MouseMove {
        x: -100_000,
        y: -100_000,
    });
    assert!(r.redraw && t.hover.is_none());
}

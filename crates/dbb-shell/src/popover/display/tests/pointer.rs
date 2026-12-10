use super::*;

fn at_track(p: &Display, i: usize, percent: i32) -> (i32, i32) {
    let b = &p.layout.displays[i];
    let t = b.track;
    (p.glass.left + t.x + t.w * percent / 100, p.glass.top + t.y)
}

#[test]
fn a_press_on_a_slider_sets_it_and_a_drag_goes_on_until_the_release() {
    let (mut p, w) = two_displays();
    let (x, y) = at_track(&p, 0, 80);
    assert!(
        p.event(Event::MouseDown {
            x,
            y,
            primary: true
        })
        .redraw
    );
    assert_eq!(p.dragging, Some(0));
    assert_eq!(log(&w), ["write Dell U2723QE 80"]);
    let (x, y) = at_track(&p, 0, 30);
    p.event(Event::MouseMove { x, y });
    assert_eq!(log(&w), ["write Dell U2723QE 30"]);
    // The drag goes on outside the band, to the ends.
    p.event(Event::MouseMove { x: -500, y: 5000 });
    assert_eq!(log(&w), ["write Dell U2723QE 0"]);
    p.event(Event::MouseUp {
        x,
        y,
        primary: true,
    });
    assert_eq!(p.dragging, None);
    // Another monitor's slider is its own.
    let (x, y) = at_track(&p, 1, 100);
    p.event(Event::MouseDown {
        x,
        y,
        primary: true,
    });
    assert_eq!(log(&w), ["write LG 27GL850 100"]);
    p.event(Event::CaptureLost);
    assert_eq!(p.dragging, None, "nobody will release the button");
}

#[test]
fn the_echo_of_our_own_write_does_not_move_the_thumb_while_it_is_held() {
    let (mut p, w) = two_displays();
    let (x, y) = at_track(&p, 0, 80);
    p.event(Event::MouseDown {
        x,
        y,
        primary: true,
    });
    w.borrow_mut().brightness[0].1 = Brightness::Level { percent: 55 };
    assert_eq!(p.external_changed(), Reply::IDLE);
    assert_eq!(p.model.displays[0].slider, Slider::Level(80));
    // Once released the monitor's own value wins: the release reads the news that was skipped.
    assert!(
        p.event(Event::MouseUp {
            x,
            y,
            primary: true,
        })
        .redraw
    );
    assert_eq!(p.model.displays[0].slider, Slider::Level(55));
    assert_eq!(p.external_changed(), Reply::IDLE, "nothing is read twice");
}

#[test]
fn the_wheel_over_a_slider_moves_it_by_five_a_notch_and_elsewhere_does_nothing() {
    let (mut p, w) = two_displays();
    let (x, y) = at_track(&p, 1, 50);
    assert!(p.event(Event::Wheel { x, y, delta: 120 }).redraw);
    assert_eq!(log(&w), ["write LG 27GL850 55"]);
    p.event(Event::Wheel { x, y, delta: -240 });
    assert_eq!(log(&w), ["write LG 27GL850 45"]);
    // A precision wheel adds up to a notch first.
    assert!(!p.event(Event::Wheel { x, y, delta: 60 }).redraw);
    assert!(log(&w).is_empty());
    assert!(p.event(Event::Wheel { x, y, delta: 60 }).redraw);
    assert_eq!(log(&w), ["write LG 27GL850 50"]);
    let (sx, sy) = screen(&p, p.layout.settings);
    assert!(
        !p.event(Event::Wheel {
            x: sx,
            y: sy,
            delta: 120
        })
        .redraw
    );
    assert!(log(&w).is_empty());
}

#[test]
fn a_click_on_the_hdr_pill_asks_the_worker_and_shows_the_pill_switching() {
    let (mut p, w) = two_displays();
    let pill = p.layout.displays[0].pill.unwrap();
    click(&mut p, pill);
    assert_eq!(log(&w), ["hdr Dell U2723QE true"]);
    assert_eq!(p.model.displays[0].pill, Some(Pill::Switching { on: true }));
    // While it switches the pill takes no input.
    click(&mut p, pill);
    assert!(log(&w).is_empty());
    // The worker reported: HDR is on; a click now switches it off.
    w.borrow_mut().displays[0].hdr = Hdr::On { active: true };
    // An HDR outcome makes the snapshot stale.
    w.borrow_mut().stale = true;
    p.external_changed();
    assert_eq!(p.model.displays[0].pill, Some(Pill::On));
    click(&mut p, pill);
    assert_eq!(log(&w), ["hdr Dell U2723QE false"]);
}

#[test]
fn a_limited_pill_and_a_display_without_hdr_do_nothing_when_clicked() {
    let w = world(vec![display(1, "Laptop", Hdr::Limited)]);
    let mut p = popover_in(&w);
    assert_eq!(p.model.displays[0].pill, Some(Pill::Limited));
    assert_eq!(p.model.displays[0].note, Some(model::NOTE_LIMITED));
    let pill = p.layout.displays[0].pill.unwrap();
    click(&mut p, pill);
    assert!(log(&w).is_empty());
}

#[test]
fn a_mode_row_that_validates_asks_for_the_mode_and_closes() {
    let (mut p, w) = two_displays();
    let r = click_layout(&mut p, |l| l.modes[1]);
    assert!(r.close);
    assert_eq!(log(&w), ["mode Clone"]);
}

#[test]
fn the_current_mode_and_a_dimmed_row_do_nothing() {
    let (mut p, w) = two_displays();
    w.borrow_mut().modes = Some(modes(&[Topology::Extend, Topology::External]));
    p.external_changed();
    // Extend is current.
    assert!(!click_layout(&mut p, |l| l.modes[2]).close);
    // Duplicate does not validate.
    assert!(!click_layout(&mut p, |l| l.modes[1]).close);
    assert!(log(&w).is_empty());
    assert!(click_layout(&mut p, |l| l.modes[3]).close);
    assert_eq!(log(&w), ["mode External"]);
}

#[test]
fn the_mode_rows_are_dimmed_while_a_revert_is_pending() {
    let (mut p, w) = two_displays();
    w.borrow_mut().pending = true;
    assert!(p.external_changed().redraw);
    assert!(p.model.modes.iter().all(|m| !m.enabled));
    assert_eq!(p.model.mode_line.as_deref(), Some(model::PENDING_LINE));
    assert!(!click_layout(&mut p, |l| l.modes[1]).close);
    assert!(log(&w).is_empty());
}

#[test]
fn the_settings_row_opens_the_display_settings_and_closes() {
    let (mut p, w) = two_displays();
    let r = click_layout(&mut p, |l| l.settings);
    assert!(r.close);
    assert_eq!(log(&w), ["settings"]);
}

#[test]
fn a_press_that_ends_elsewhere_is_no_click() {
    let (mut p, w) = two_displays();
    let (x, y) = screen(&p, p.layout.settings);
    p.event(Event::MouseDown {
        x,
        y,
        primary: true,
    });
    let (ox, oy) = screen(&p, p.layout.modes[1]);
    let r = p.event(Event::MouseUp {
        x: ox,
        y: oy,
        primary: true,
    });
    assert!(!r.close && r.redraw);
    // The middle and right buttons press nothing.
    p.event(Event::MouseDown {
        x,
        y,
        primary: false,
    });
    assert_eq!(p.pressed, None);
    assert!(log(&w).is_empty());
}

#[test]
fn the_hover_follows_the_pointer_over_what_takes_input_only() {
    let (mut p, _) = two_displays();
    let (x, y) = screen(&p, p.layout.modes[0]);
    assert!(p.event(Event::MouseMove { x, y }).redraw);
    assert_eq!(p.hover, Some(Target::Mode(0)));
    assert!(!p.event(Event::MouseMove { x, y }).redraw, "same row");
    let (cx, cy) = screen(&p, p.layout.modes[2]);
    assert!(p.event(Event::MouseMove { x: cx, y: cy }).redraw);
    assert_eq!(p.hover, None, "the current mode is no target");
}

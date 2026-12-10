use super::super::input::Focus;
use super::*;

fn pick(action: Action, i: usize) -> Pick {
    Pick {
        action,
        path: PathBuf::from(format!("C:\\dl\\file{i}.txt")),
    }
}

#[test]
fn hover_lights_the_cell_and_redraws_only_on_a_change() {
    let mut s = stack(7);
    let (x, y) = at(&s, 3);
    assert!(s.event(Event::MouseMove { x, y }).redraw);
    assert_eq!(s.lit(), Some(Focus::Item(3)));
    assert!(
        !s.event(Event::MouseMove { x: x + 1, y }).redraw,
        "same cell"
    );
    let (x, y) = footer_at(&s);
    assert!(s.event(Event::MouseMove { x, y }).redraw);
    assert_eq!(s.lit(), Some(Focus::Footer));
    assert!(s.event(Event::MouseMove { x: -50, y: -50 }).redraw);
    assert_eq!(s.lit(), None);
}

#[test]
fn the_pointer_takes_the_lit_item_from_the_keyboard() {
    let mut s = stack(7);
    s.event(Event::Key(crate::popover::VK_END));
    assert_eq!(s.lit(), Some(Focus::Item(6)));
    let (x, y) = at(&s, 1);
    s.event(Event::MouseMove { x, y });
    s.event(Event::MouseMove { x: -50, y: -50 });
    assert_eq!(s.lit(), None);
}

#[test]
fn a_click_on_an_item_opens_it() {
    let mut s = stack(7);
    let p = at(&s, 4);
    let r = click(&mut s, p, true);
    assert!(r.close);
    assert_eq!(sent(), vec![pick(Action::Open(4), 4)]);
}

#[test]
fn nothing_is_delivered_until_the_popover_is_closed() {
    let mut s = stack(3);
    let (x, y) = at(&s, 0);
    s.event(Event::MouseDown {
        x,
        y,
        primary: true,
    });
    let r = s.event(Event::MouseUp {
        x,
        y,
        primary: true,
    });
    assert!(r.close);
    assert!(sent().is_empty());
    s.closed(CloseReason::Content);
    assert_eq!(sent().len(), 1);
}

#[test]
fn the_footer_link_opens_the_folder() {
    let mut s = stack(7);
    let p = footer_at(&s);
    assert!(click(&mut s, p, true).close);
    assert_eq!(
        sent(),
        vec![Pick {
            action: Action::OpenFolder,
            path: PathBuf::from("C:\\dl")
        }]
    );
}

#[test]
fn a_release_on_another_cell_is_no_click() {
    let mut s = stack(7);
    let (x, y) = at(&s, 0);
    s.event(Event::MouseDown {
        x,
        y,
        primary: true,
    });
    let (x2, y2) = at(&s, 1);
    let r = s.event(Event::MouseUp {
        x: x2,
        y: y2,
        primary: true,
    });
    assert!(!r.close);
    assert!(r.redraw, "the pressed plate goes back");
    assert!(sent().is_empty());
}

#[test]
fn a_release_without_a_press_here_is_nothing() {
    let mut s = stack(7);
    let (x, y) = at(&s, 2);
    assert!(
        !s.event(Event::MouseUp {
            x,
            y,
            primary: true
        })
        .close
    );
    // A press on nothing, released on a cell.
    s.event(Event::MouseDown {
        x: -9,
        y: -9,
        primary: true,
    });
    assert!(
        !s.event(Event::MouseUp {
            x,
            y,
            primary: true
        })
        .close
    );
}

#[test]
fn a_press_with_one_button_released_with_the_other_is_no_click() {
    let mut s = stack(7);
    let (x, y) = at(&s, 2);
    s.event(Event::MouseDown {
        x,
        y,
        primary: true,
    });
    assert!(
        !s.event(Event::MouseUp {
            x,
            y,
            primary: false
        })
        .close
    );
}

#[test]
fn capture_lost_drops_the_press() {
    let mut s = stack(7);
    let (x, y) = at(&s, 2);
    s.event(Event::MouseDown {
        x,
        y,
        primary: true,
    });
    assert!(s.event(Event::CaptureLost).redraw);
    assert!(
        !s.event(Event::MouseUp {
            x,
            y,
            primary: true
        })
        .close
    );
    assert!(!s.event(Event::CaptureLost).redraw);
}

#[test]
fn right_click_asks_for_our_menu_and_shift_for_the_shell_menu() {
    let mut s = stack(7);
    let p = at(&s, 5);
    assert!(click(&mut s, p, false).close);
    assert_eq!(
        sent()[0],
        pick(
            Action::Menu {
                item: 5,
                at: p,
                shell: false
            },
            5
        )
    );
    let mut s = stack(7);
    SHIFT.with(|v| v.set(true));
    assert!(click(&mut s, p, false).close);
    assert!(matches!(
        sent()[0].action,
        Action::Menu {
            item: 5,
            shell: true,
            ..
        }
    ));
}

#[test]
fn right_click_on_the_footer_or_nothing_does_nothing() {
    let mut s = stack(7);
    let p = footer_at(&s);
    assert!(!click(&mut s, p, false).close);
    assert!(!click(&mut s, (-5, -5), false).close);
    assert!(sent().is_empty());
}

#[test]
fn a_press_that_stays_in_the_threshold_is_no_drag() {
    let mut s = stack(7);
    let (x, y) = at(&s, 2);
    s.event(Event::MouseDown {
        x,
        y,
        primary: true,
    });
    for (dx, dy) in [(4, 0), (-4, 0), (0, 4), (0, -4), (3, 3)] {
        let r = s.event(Event::MouseMove {
            x: x + dx,
            y: y + dy,
        });
        assert!(!r.close, "({dx}, {dy})");
    }
    // Back on the same cell, the release is still a click.
    assert!(click_up(&mut s, x, y).close);
    assert_eq!(sent(), vec![pick(Action::Open(2), 2)]);
}

fn click_up(s: &mut Stack, x: i32, y: i32) -> Reply {
    let r = s.event(Event::MouseUp {
        x,
        y,
        primary: true,
    });
    finish(s, r)
}

#[test]
fn past_the_threshold_a_drag_of_the_item_starts() {
    for (dx, dy) in [(5, 0), (-5, 0), (0, 5), (0, -5), (30, 30)] {
        let mut s = stack(7);
        let (x, y) = at(&s, 2);
        s.event(Event::MouseDown {
            x,
            y,
            primary: true,
        });
        let r = s.event(Event::MouseMove {
            x: x + dx,
            y: y + dy,
        });
        assert!(r.close, "({dx}, {dy})");
        s.closed(CloseReason::Content);
        assert_eq!(sent(), vec![pick(Action::DragOut(2), 2)], "({dx}, {dy})");
        // The release that follows is nothing: the press went with the drag.
        assert!(
            !s.event(Event::MouseUp {
                x,
                y,
                primary: true
            })
            .close
        );
    }
}

#[test]
fn only_the_left_button_on_an_item_drags() {
    let mut s = stack(7);
    let (x, y) = at(&s, 2);
    s.event(Event::MouseDown {
        x,
        y,
        primary: false,
    });
    assert!(!s.event(Event::MouseMove { x: x + 40, y }).close);
    let mut s = stack(7);
    let (x, y) = footer_at(&s);
    s.event(Event::MouseDown {
        x,
        y,
        primary: true,
    });
    assert!(!s.event(Event::MouseMove { x: x + 4, y }).close);
    assert!(!s.event(Event::MouseMove { x: x + 40, y }).close);
}

#[test]
fn the_drag_uses_the_system_threshold() {
    let mut s = stack(7);
    s.hooks.drag = || (20, 8);
    let (x, y) = at(&s, 2);
    s.event(Event::MouseDown {
        x,
        y,
        primary: true,
    });
    assert!(!s.event(Event::MouseMove { x: x + 20, y }).close);
    assert!(!s.event(Event::MouseMove { x, y: y + 8 }).close);
    assert!(s.event(Event::MouseMove { x, y: y + 9 }).close);
}

#[test]
fn closing_without_a_pick_delivers_nothing_and_ends_the_open_state() {
    let mut s = stack(7);
    assert!(is_open());
    s.closed(CloseReason::Dismissed);
    assert!(sent().is_empty());
    assert!(!is_open());
}

#[test]
fn middle_button_and_wheel_do_nothing() {
    let mut s = stack(7);
    let (x, y) = at(&s, 2);
    assert!(s.wants_middle());
    for e in [
        Event::MiddleDown { x, y },
        Event::MiddleUp { x, y },
        Event::Wheel { x, y, delta: 120 },
    ] {
        assert_eq!(s.event(e), Reply::IDLE);
    }
}

use super::*;
use crate::popover::pin::Pin;

fn key(v: &mut Keyboard, vk: u32) -> Reply {
    v.event(Event::Key(vk))
}

/// A popover whose front app has the French layout; the focus is on the entry `n` (0-based).
fn focused_on(n: usize) -> Keyboard {
    let mut v = popover(three(), Some(FR));
    for _ in 0..=n {
        key(&mut v, VK_DOWN);
    }
    assert_eq!(v.focus, Some(Target::Entry(n)));
    v
}

#[test]
fn down_and_tab_walk_the_rows_then_the_settings_row_round() {
    let mut v = popover(three(), Some(FR));
    for vk in [VK_DOWN, VK_TAB] {
        v.focus = None;
        let mut seen = Vec::new();
        for _ in 0..5 {
            assert!(key(&mut v, vk).redraw, "the plate moves");
            seen.push(v.focus.unwrap());
        }
        assert_eq!(
            seen,
            [
                Target::Entry(0),
                Target::Entry(1),
                Target::Entry(2),
                Target::Settings,
                Target::Entry(0)
            ]
        );
    }
}

#[test]
fn up_walks_backwards_from_the_settings_row() {
    let mut v = popover(three(), Some(FR));
    key(&mut v, VK_UP);
    assert_eq!(v.focus, Some(Target::Settings));
    key(&mut v, VK_UP);
    assert_eq!(v.focus, Some(Target::Entry(2)));
    key(&mut v, VK_UP);
    key(&mut v, VK_UP);
    assert_eq!(v.focus, Some(Target::Entry(0)));
    key(&mut v, VK_UP);
    assert_eq!(v.focus, Some(Target::Settings), "round");
}

#[test]
fn escape_closes_without_a_switch() {
    let mut v = focused_on(1);
    assert!(key(&mut v, VK_ESCAPE).close);
    v.closed(CloseReason::Content);
    assert!(calls().is_empty());
}

#[test]
fn enter_and_space_pick_the_focused_entry_and_the_switch_waits_for_the_close() {
    for vk in [VK_RETURN, VK_SPACE] {
        let mut v = focused_on(1);
        let r = key(&mut v, vk);
        assert!(r.close, "the pick closes the popover");
        assert!(calls().is_empty(), "the foreground goes back first");
        v.closed(CloseReason::Content);
        assert_eq!(calls(), [format!("pick {CAME_FROM} EN false")]);
    }
}

#[test]
fn enter_with_nothing_focused_does_nothing() {
    let mut v = popover(three(), Some(FR));
    assert_eq!(key(&mut v, VK_RETURN), Reply::IDLE);
    assert_eq!(key(&mut v, VK_SPACE), Reply::IDLE);
    v.closed(CloseReason::Content);
    assert!(calls().is_empty());
}

#[test]
fn other_keys_do_nothing() {
    let mut v = popover(three(), Some(FR));
    assert_eq!(key(&mut v, 0x41), Reply::IDLE);
}

#[test]
fn a_pick_on_the_current_entry_closes_without_a_switch() {
    let mut v = focused_on(0);
    assert_eq!(v.current, Some(0));
    assert!(key(&mut v, VK_RETURN).close);
    v.closed(CloseReason::Content);
    assert!(calls().is_empty());
    // By click too.
    let mut v = popover(three(), Some(US));
    let row = v.layout.rows[1];
    let at = screen(&v, row);
    assert!(click(&mut v, at).close);
    v.closed(CloseReason::Content);
    assert!(calls().is_empty());
}

#[test]
fn a_pick_records_the_window_taken_when_the_popover_was_made() {
    let mut v = popover(three(), Some(FR));
    // The foreground changes while the popover is open (it holds it: only another program's window could).
    set_front(IN_FRONT);
    let row = v.layout.rows[2];
    let at = screen(&v, row);
    assert!(click(&mut v, at).close);
    v.closed(CloseReason::Content);
    assert_eq!(calls(), [format!("pick {CAME_FROM} DE false")]);
}

#[test]
fn the_switch_is_handed_over_once() {
    let mut v = focused_on(2);
    key(&mut v, VK_RETURN);
    v.closed(CloseReason::Content);
    v.closed(CloseReason::Content);
    assert_eq!(calls().len(), 1);
}

#[test]
fn a_pick_tells_whether_each_window_keeps_its_own_layout() {
    let mut s = three();
    s.per_window = true;
    let mut v = popover(s, Some(FR));
    v.event(Event::Key(VK_UP));
    v.event(Event::Key(VK_UP));
    assert_eq!(v.focus, Some(Target::Entry(2)));
    key(&mut v, VK_RETURN);
    v.closed(CloseReason::Content);
    assert_eq!(calls(), [format!("pick {CAME_FROM} DE true")]);
}

#[test]
fn a_press_and_a_release_on_the_same_row_pick_it() {
    let mut v = popover(three(), Some(FR));
    let (x, y) = screen(&v, v.layout.rows[1]);
    v.event(Event::MouseDown {
        x,
        y,
        primary: true,
    });
    let (x2, y2) = screen(&v, v.layout.rows[2]);
    assert!(
        !v.event(Event::MouseUp {
            x: x2,
            y: y2,
            primary: true
        })
        .close,
        "released on another row"
    );
    // A secondary button never clicks.
    v.event(Event::MouseDown {
        x,
        y,
        primary: false,
    });
    assert!(
        !v.event(Event::MouseUp {
            x,
            y,
            primary: false
        })
        .close
    );
    v.closed(CloseReason::Dismissed);
    assert!(calls().is_empty());
}

#[test]
fn an_outside_dismissal_switches_nothing() {
    let mut v = focused_on(1);
    v.closed(CloseReason::Dismissed);
    assert!(calls().is_empty());
}

#[test]
fn the_settings_row_opens_the_language_page_and_closes() {
    let mut v = popover(three(), Some(FR));
    let at = screen(&v, v.layout.settings);
    assert!(click(&mut v, at).close);
    assert_eq!(calls(), ["open ms-settings:regionlanguage"]);
    v.closed(CloseReason::Content);
    assert!(calls().is_empty(), "no switch");
}

#[test]
fn hovering_and_the_press_move_the_plate() {
    let mut v = popover(three(), Some(FR));
    let (x, y) = screen(&v, v.layout.rows[0]);
    assert!(v.event(Event::MouseMove { x, y }).redraw);
    assert_eq!(v.hover, Some(Target::Entry(0)));
    assert!(!v.event(Event::MouseMove { x, y }).redraw, "same row");
    assert!(
        v.event(Event::MouseDown {
            x,
            y,
            primary: true
        })
        .redraw
    );
    assert_eq!(v.pressed, Some(Target::Entry(0)));
    assert!(v.event(Event::CaptureLost).redraw);
    assert_eq!(v.pressed, None);
}

// --- pinned ------------------------------------------------------------------------------------------------------

#[test]
fn a_pinned_pick_targets_the_window_in_front_outside_dbb_at_the_pick() {
    let v = popover(three(), Some(FR));
    let at = screen(&v, v.layout.rows[1]);
    let mut pinned = Pin::new(v, true);
    // The user went to another program while the popover stayed open.
    set_front(IN_FRONT);
    let r = click(&mut pinned, at);
    assert!(!r.close, "a pinned popover stays open");
    assert_eq!(calls(), [format!("pick {IN_FRONT} EN false")]);
    // Closing it later switches nothing more.
    pinned.closed(CloseReason::Content);
    assert!(calls().is_empty());
}

#[test]
fn a_pinned_pick_on_the_current_entry_switches_nothing() {
    let v = popover(three(), Some(US));
    let at = screen(&v, v.layout.rows[1]);
    let mut pinned = Pin::new(v, true);
    assert!(!click(&mut pinned, at).close);
    assert!(calls().is_empty());
}

#[test]
fn an_unpinned_pin_wrapper_leaves_the_pick_to_the_close() {
    let v = popover(three(), Some(FR));
    let at = screen(&v, v.layout.rows[2]);
    let mut open = Pin::new(v, false);
    set_front(IN_FRONT);
    assert!(click(&mut open, at).close);
    assert!(calls().is_empty());
    open.closed(CloseReason::Content);
    assert_eq!(calls(), [format!("pick {CAME_FROM} DE false")]);
}

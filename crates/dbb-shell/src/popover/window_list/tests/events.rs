use super::*;
use crate::popover::{VK_ESCAPE, VK_RETURN, VK_SPACE, VK_TAB};

const VK_DELETE: u32 = 0x2E;

#[test]
fn the_pointer_selects_the_card_it_is_on_and_marks_the_hover() {
    let mut l = list(3, Some(1));
    let at = on_card(&l, 2);
    let r = l.event(Event::MouseMove { x: at.0, y: at.1 });
    assert!(r.redraw && !r.close);
    assert_eq!((l.hover, l.list.selected()), (Some(2), 2));
    assert!(!l.hover_close);
    assert_eq!(
        l.event(Event::MouseMove {
            x: at.0 + 1,
            y: at.1
        }),
        Reply::IDLE,
        "the same card: nothing to draw"
    );
    // On the close glyph of the card.
    let g = on_close(&l, 2);
    assert!(l.event(Event::MouseMove { x: g.0, y: g.1 }).redraw);
    assert!(l.hover_close);
}

#[test]
fn leaving_the_cards_clears_the_hover_and_keeps_the_selection() {
    let mut l = list(3, None);
    let at = on_card(&l, 1);
    l.event(Event::MouseMove { x: at.0, y: at.1 });
    let r = l.event(Event::MouseMove { x: -50, y: -50 });
    assert!(r.redraw);
    assert_eq!((l.hover, l.list.selected()), (None, 1));
}

#[test]
fn a_click_on_a_card_activates_its_window_and_closes_the_list() {
    let mut l = list(3, Some(1));
    let r = click(&mut l, Body(2));
    assert!(r.close);
    assert_eq!(calls(), [Call::Activate(3)]);
    assert!(
        l.gives_foreground(),
        "the activated window keeps the foreground"
    );
}

#[test]
fn a_click_on_the_card_of_the_front_window_minimises_it() {
    let mut l = list(3, Some(2));
    let r = click(&mut l, Body(1));
    assert!(r.close);
    assert_eq!(calls(), [Call::Minimize(2)]);
    assert!(
        !l.gives_foreground(),
        "the host gives the foreground back, to a window that is not minimised"
    );
}

#[test]
fn a_front_window_that_is_minimised_meanwhile_is_activated() {
    MINIMIZED.with(|m| m.borrow_mut().push(2));
    let mut l = list(3, Some(2));
    click(&mut l, Body(1));
    assert_eq!(calls(), [Call::Activate(2)]);
}

#[test]
fn a_press_and_a_release_on_two_cards_picks_nothing() {
    let mut l = list(3, None);
    down(&mut l, Body(0));
    let r = up(&mut l, Body(1));
    assert!(!r.close);
    assert_eq!(calls(), []);
    // A release alone is not a click.
    assert!(!up(&mut l, Body(1)).close);
    assert_eq!(calls(), []);
}

#[test]
fn the_right_button_and_a_press_outside_the_cards_pick_nothing() {
    let mut l = list(3, None);
    let at = on_card(&l, 1);
    l.event(Event::MouseDown {
        x: at.0,
        y: at.1,
        primary: false,
    });
    let r = l.event(Event::MouseUp {
        x: at.0,
        y: at.1,
        primary: false,
    });
    assert!(!r.close);
    // The panel's padding is on no card.
    let pad = (l.glass.left + 1, l.glass.top + 1);
    assert!(!click(&mut l, pad).close);
    assert_eq!(calls(), []);
}

#[test]
fn the_close_glyph_closes_the_window_and_the_list_stays() {
    let mut l = list(3, None);
    let r = click(&mut l, Glyph(1));
    assert!(
        !r.close,
        "the card goes when the tracker reports the window gone"
    );
    assert_eq!(calls(), [Call::Close(2)]);
    assert_eq!(l.list.len(), 3);
}

#[test]
fn a_press_on_the_glyph_released_on_the_card_body_does_neither() {
    let mut l = list(3, None);
    down(&mut l, Glyph(1));
    up(&mut l, Body(1));
    assert_eq!(calls(), []);
}

#[test]
fn the_middle_button_closes_the_window_of_the_card_it_clicked() {
    let mut l = list(3, None);
    let at = on_card(&l, 2);
    l.event(Event::MiddleDown { x: at.0, y: at.1 });
    let r = l.event(Event::MiddleUp { x: at.0, y: at.1 });
    assert!(!r.close);
    assert_eq!(calls(), [Call::Close(3)]);
}

#[test]
fn a_middle_press_released_on_another_card_closes_nothing() {
    let mut l = list(3, None);
    let (a, b) = (on_card(&l, 0), on_card(&l, 1));
    l.event(Event::MiddleDown { x: a.0, y: a.1 });
    l.event(Event::MiddleUp { x: b.0, y: b.1 });
    l.event(Event::MiddleUp { x: b.0, y: b.1 });
    assert_eq!(calls(), []);
}

#[test]
fn enter_and_space_pick_the_selected_card() {
    for vk in [VK_RETURN, VK_SPACE] {
        CALLS.with(|c| c.borrow_mut().clear());
        let mut l = list(3, None);
        l.event(Event::Key(VK_RIGHT));
        let r = l.event(Event::Key(vk));
        assert!(r.close);
        assert_eq!(calls(), [Call::Activate(2)], "key {vk:#x}");
    }
}

#[test]
fn delete_closes_the_window_of_the_selected_card_and_the_list_stays() {
    let mut l = list(3, Some(3));
    let r = l.event(Event::Key(VK_DELETE));
    assert!(!r.close);
    assert_eq!(calls(), [Call::Close(3)]);
    assert_eq!(l.list.len(), 3);
}

#[test]
fn escape_closes_the_list_and_touches_no_window() {
    let mut l = list(3, Some(2));
    let r = l.event(Event::Key(VK_ESCAPE));
    assert!(r.close);
    assert_eq!(calls(), []);
    assert!(
        !l.gives_foreground(),
        "the foreground goes back to the user's window"
    );
}

#[test]
fn the_arrows_walk_the_cards_and_wrap() {
    let mut l = list(3, None);
    let walk = |l: &mut WindowList, vk| {
        assert!(l.event(Event::Key(vk)).redraw, "key {vk:#x}");
        l.list.selected()
    };
    assert_eq!(walk(&mut l, VK_RIGHT), 1);
    assert_eq!(walk(&mut l, VK_RIGHT), 2);
    assert_eq!(walk(&mut l, VK_RIGHT), 0, "wraps");
    assert_eq!(walk(&mut l, VK_LEFT), 2, "wraps back");
    assert_eq!(walk(&mut l, VK_HOME), 0);
    assert_eq!(walk(&mut l, VK_END), 2);
    assert_eq!(walk(&mut l, VK_TAB), 0);
}

#[test]
fn shift_tab_walks_back() {
    let mut l = list(3, None);
    SHIFT.set(true);
    l.event(Event::Key(VK_TAB));
    assert_eq!(l.list.selected(), 2);
    SHIFT.set(false);
}

#[test]
fn up_and_down_walk_a_list_that_has_no_thumbnails() {
    let mut l = list(30, None);
    assert!(l.layout.list_mode);
    l.event(Event::Key(VK_DOWN));
    l.event(Event::Key(VK_DOWN));
    assert_eq!(l.list.selected(), 2);
    l.event(Event::Key(VK_UP));
    assert_eq!(l.list.selected(), 1);
}

#[test]
fn walking_scrolls_the_selection_into_view_in_a_list() {
    let mut l = list(30, None);
    l.event(Event::Key(VK_END));
    assert_eq!(l.list.selected(), 29);
    assert!(l.layout.rects(29).is_some(), "the last card is visible");
}

#[test]
fn a_key_takes_the_lit_card_from_the_pointer() {
    let mut l = list(3, None);
    let at = on_card(&l, 0);
    l.event(Event::MouseMove { x: at.0, y: at.1 });
    l.event(Event::Key(VK_RIGHT));
    assert_eq!(l.hover, None);
    assert_eq!(l.list.selected(), 1);
}

#[test]
fn losing_the_capture_forgets_a_press() {
    let mut l = list(3, None);
    down(&mut l, Body(1));
    l.event(Event::CaptureLost);
    assert!(!up(&mut l, Body(1)).close);
    assert_eq!(calls(), []);
}

#[test]
fn keys_do_nothing_on_an_empty_list_but_escape() {
    let mut l = list(0, None);
    assert_eq!(l.event(Event::Key(VK_RETURN)), Reply::IDLE);
    assert_eq!(l.event(Event::Key(VK_DELETE)), Reply::IDLE);
    assert!(l.event(Event::Key(VK_ESCAPE)).close);
}

#[test]
fn only_the_hover_preview_closes_without_telling_the_dock_a_menu_closed() {
    use crate::popup::Content;
    // A right click on an icon closes the preview first and then opens the menu that holds the dock: the preview's close
    // must not post `POPUP_CLOSED`, which would drop that hold.
    let mut l = list(2, None);
    assert!(l.announces_close(), "the list is a popup like a menu");
    l.preview = true;
    assert!(!l.announces_close());
}

use super::*;

fn titles(l: &WindowList) -> Vec<String> {
    l.list.cards().iter().map(|c| c.title.clone()).collect()
}

fn hwnds(l: &WindowList) -> Vec<Hwnd> {
    l.list.cards().iter().map(|c| c.hwnd).collect()
}

#[test]
fn a_window_that_closed_loses_its_card_and_the_panel_shrinks_around_the_rest() {
    let mut l = list(3, None);
    let wide = l.layout.panel.w;
    let r = l.follow(Some(app(&[1, 3])));
    assert!(r.redraw && !r.close);
    assert_eq!(hwnds(&l), [1, 3]);
    assert!(l.layout.panel.w < wide);
    assert_eq!(
        (l.glass.width(), l.glass.height()),
        (l.layout.panel.w, l.layout.panel.h),
        "the panel is placed again for the new size"
    );
    assert_eq!(l.plan()[0].glass, l.glass);
}

#[test]
fn the_selection_stays_on_the_same_window() {
    let mut l = list(3, Some(3));
    assert_eq!(l.list.selected(), 2);
    l.follow(Some(app(&[2, 3])));
    assert_eq!(selected_hwnd(&l), Some(3));
    assert_eq!(l.list.selected(), 1);
}

#[test]
fn a_selected_window_that_closed_hands_the_selection_to_the_nearest_card() {
    let mut l = list(3, Some(3));
    l.follow(Some(app(&[1, 2])));
    assert_eq!(selected_hwnd(&l), Some(2));
}

#[test]
fn picking_after_a_window_closed_picks_the_right_window() {
    let mut l = list(3, None);
    l.follow(Some(app(&[1, 3])));
    click(&mut l, Body(1));
    assert_eq!(calls(), [Call::Activate(3)]);
}

#[test]
fn no_windows_left_or_no_app_closes_the_list() {
    let mut l = list(2, None);
    assert!(l.follow(Some(app(&[]))).close);
    assert!(l.follow(None).close);
}

#[test]
fn a_new_window_gets_a_card_at_the_end_with_its_own_title() {
    let mut l = list(2, None);
    assert!(l.follow(Some(app(&[3, 2, 1]))).redraw);
    assert_eq!(hwnds(&l), [1, 2, 3]);
    assert_eq!(titles(&l), ["window 1", "window 2", "new 3"]);
}

#[test]
fn the_same_windows_again_draw_nothing() {
    let mut l = list(2, None);
    assert_eq!(l.follow(Some(app(&[2, 1]))), Reply::IDLE);
}

#[test]
fn the_hover_follows_the_cards_when_they_move() {
    let mut l = list(3, None);
    let at = on_card(&l, 2);
    l.event(Event::MouseMove { x: at.0, y: at.1 });
    assert_eq!(l.hover, Some(2));
    // Card 0 goes: the pointer, which did not move, is now over what is left of the row's end or off the cards.
    l.follow(Some(app(&[2, 3])));
    let want = l
        .layout
        .hit(at.0 - l.glass.left, at.1 - l.glass.top)
        .map(|h| h.index);
    assert_eq!(l.hover, want);
}

#[test]
fn a_press_in_progress_is_dropped_when_the_cards_change() {
    let mut l = list(3, None);
    down(&mut l, Body(2));
    l.follow(Some(app(&[1, 2])));
    assert!(
        !up(&mut l, Body(1)).close,
        "the index may be another window now"
    );
}

#[test]
fn an_update_goes_through_the_snapshot_to_the_content() {
    snapshot::set_open(Some(AppId::Path("c:\\a.exe".into())));
    let mut l = list(3, None);
    assert_eq!(l.external_changed(), Reply::IDLE, "nothing came");
    assert!(snapshot::update_with(|_| Some(app(&[1, 2])), || {}));
    let r = l.external_changed();
    assert!(r.redraw);
    assert_eq!(hwnds(&l), [1, 2]);
    assert_eq!(l.external_changed(), Reply::IDLE, "taken once");
    snapshot::set_open(None);
}

#[test]
fn closing_the_popup_forgets_the_list() {
    let mut l = list(2, None);
    l.open = snapshot::set_open(Some(AppId::Path("c:\\a.exe".into())));
    l.closed(CloseReason::Dismissed);
    assert!(
        !snapshot::update_with(|_| None, || {}),
        "no list is open any more"
    );
}

#[test]
fn a_list_that_another_list_replaced_leaves_the_new_one_open_when_it_closes() {
    // The popover makes the new content (which opens its list) before it closes the old one.
    let mut old = list(2, None);
    old.open = snapshot::set_open(Some(AppId::Path("c:\\a.exe".into())));
    let mut new = list(3, None);
    new.open = snapshot::set_open(Some(AppId::Path("c:\\b.exe".into())));
    old.closed(CloseReason::Dismissed);
    assert!(
        snapshot::update_with(
            |id| Some(AppInfo {
                id: id.clone(),
                ..app(&[1, 2])
            }),
            || {}
        ),
        "the new list still follows its app"
    );
    assert!(new.external_changed().redraw, "it takes the update");
    new.closed(CloseReason::Dismissed);
    assert!(!snapshot::update_with(|_| None, || {}), "now none is open");
}

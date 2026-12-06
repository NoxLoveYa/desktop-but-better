use super::*;

#[test]
fn the_keys_walk_the_grid_select_and_open_the_menu() {
    let mut t = popover(
        (1..=8)
            .map(|u| view(u, 0, false))
            .chain([view(9, 4, false)])
            .collect(),
    );
    assert_eq!(t.layout.cols, 6);
    assert!(
        !t.event(Event::Key(VK_RETURN)).close,
        "nothing has the focus"
    );
    assert!(t.event(Event::Key(VK_TAB)).redraw);
    assert_eq!(t.focus, Some(0));
    t.event(Event::Key(VK_RIGHT));
    t.event(Event::Key(VK_DOWN));
    assert_eq!(t.focus, Some(7), "down keeps the column: 1 + 6");
    t.event(Event::Key(VK_UP));
    assert_eq!(t.focus, Some(1));
    t.event(Event::Key(VK_UP));
    assert_eq!(t.focus, Some(1), "the top row has nothing above");
    t.event(Event::Key(VK_LEFT));
    t.event(Event::Key(VK_LEFT));
    assert_eq!(t.focus, Some(0));
    t.event(Event::Key(VK_END));
    assert_eq!(t.focus, Some(8));
    t.event(Event::Key(VK_DOWN));
    assert_eq!(t.focus, Some(8));
    t.event(Event::Key(VK_HOME));
    assert_eq!(t.focus, Some(0));
    // Enter selects: left click events for an old icon, NIN_KEYSELECT for a version 4 one.
    assert!(key(&mut t, VK_RETURN).close);
    assert_eq!(sent()[0].events, [WM_LBUTTONDOWN, WM_LBUTTONUP]);
    t.event(Event::Key(VK_END));
    assert!(key(&mut t, VK_SPACE).close);
    assert_eq!(sent()[0].events, [NIN_KEYSELECT]);
    t.event(Event::Key(VK_HOME));
    assert!(key(&mut t, VK_APPS).close);
    assert_eq!(sent()[0].events, [WM_RBUTTONDOWN, WM_RBUTTONUP]);
    t.event(Event::Key(VK_END));
    key(&mut t, VK_APPS);
    assert_eq!(
        sent()[0].events,
        [WM_CONTEXTMENU],
        "a key is no mouse: no button messages for a version 4 icon"
    );
    assert!(t.event(Event::Key(VK_ESCAPE)).close);
    let other = t.event(Event::Key(0x41));
    assert!(!other.close && !other.redraw);
}

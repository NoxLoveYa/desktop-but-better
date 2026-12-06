use super::*;

#[test]
fn the_keys_set_the_volume_and_escape_closes() {
    let mut v = popover(0.4, false);
    assert!(v.event(Event::Key(VK_RIGHT)).redraw);
    assert_eq!(calls(), ["volume 0.42"]);
    v.event(Event::Key(VK_PRIOR));
    assert_eq!(calls(), ["volume 0.52"]);
    v.event(Event::Key(VK_END));
    assert_eq!(calls(), ["volume 1.00"]);
    assert!(!v.event(Event::Key(VK_END)).redraw, "already at 100");
    assert!(calls().is_empty());
    v.event(Event::Key(VK_HOME));
    assert_eq!(calls(), ["volume 0.00"]);
    assert!(v.event(Event::Key(VK_ESCAPE)).close);
    let r = v.event(Event::Key(0x41));
    assert!(!r.close && !r.redraw);
}

#[test]
fn the_wheel_over_the_popover_moves_the_slider_by_notches() {
    let mut v = popover(0.4, false);
    let (x, y) = screen(&v, v.layout.settings);
    assert!(v.event(Event::Wheel { x, y, delta: 120 }).redraw);
    assert_eq!(calls(), ["volume 0.42"]);
    v.event(Event::Wheel { x, y, delta: -240 });
    assert_eq!(calls(), ["volume 0.38"]);
    // A precision wheel: nothing until the deltas add up to a notch.
    assert!(!v.event(Event::Wheel { x, y, delta: 60 }).redraw);
    assert!(calls().is_empty());
    assert!(v.event(Event::Wheel { x, y, delta: 60 }).redraw);
    assert_eq!(calls(), ["volume 0.40"]);
    // At the end nothing more is sent.
    v.event(Event::Key(VK_END));
    calls();
    assert!(!v.event(Event::Wheel { x, y, delta: 120 }).redraw);
    assert!(calls().is_empty());
}

#[test]
fn m_mutes_and_tab_walks_the_controls_before_enter_presses_one() {
    let mut v = popover(0.4, false);
    v.event(Event::Char('m'));
    assert_eq!(calls(), ["muted true"]);
    v.event(Event::Char('M'));
    assert_eq!(calls(), ["muted false"]);
    // Nothing has the focus: Enter does nothing.
    assert!(!v.event(Event::Key(VK_RETURN)).close);
    v.event(Event::Key(VK_TAB));
    assert_eq!(v.focus, Some(Target::Track));
    v.event(Event::Key(VK_TAB));
    assert_eq!(v.focus, Some(Target::Mute));
    v.event(Event::Key(VK_SPACE));
    assert_eq!(calls(), ["muted true"]);
    v.event(Event::Key(VK_TAB));
    assert_eq!(v.focus, Some(Target::Settings));
    assert!(v.event(Event::Key(VK_RETURN)).close);
    assert_eq!(calls(), ["settings"]);
    v.event(Event::Key(VK_TAB));
    assert_eq!(v.focus, Some(Target::Track), "round");
}

use super::*;

fn key(v: &mut Bluetooth, vk: u32) -> Reply {
    v.event(Event::Key(vk))
}

/// The mouse (connected) is row 0, the headset (audio, not connected) row 1: its button is the only one.
fn with_a_headset() -> Bluetooth {
    popover(state(RadioState::On, vec![headset(false), mouse()]))
}

#[test]
fn the_keys_walk_the_switch_the_button_and_the_settings_row() {
    let mut v = with_a_headset();
    assert!(!key(&mut v, VK_RETURN).close, "nothing focused");
    assert!(calls().is_empty());
    assert!(key(&mut v, VK_DOWN).redraw);
    assert_eq!(v.focus, Some(Target::Switch));
    key(&mut v, VK_TAB);
    assert_eq!(v.focus, Some(Target::Button(1)));
    key(&mut v, VK_DOWN);
    assert_eq!(v.focus, Some(Target::Settings));
    key(&mut v, VK_DOWN);
    assert_eq!(v.focus, Some(Target::Switch), "round");
    key(&mut v, VK_UP);
    assert_eq!(v.focus, Some(Target::Settings));
    key(&mut v, VK_UP);
    assert_eq!(v.focus, Some(Target::Button(1)));
}

#[test]
fn enter_and_space_press_the_focused_control() {
    let mut v = with_a_headset();
    key(&mut v, VK_DOWN);
    let r = key(&mut v, VK_RETURN);
    assert!(r.redraw && !r.close);
    assert_eq!(
        calls(),
        ["radio off"],
        "the radio is on: the switch turns it off"
    );
    key(&mut v, VK_TAB);
    let r = key(&mut v, VK_SPACE);
    assert!(!r.close, "a connect keeps the popover open");
    assert_eq!(calls(), ["connect hs"]);
    key(&mut v, VK_TAB);
    assert!(key(&mut v, VK_RETURN).close);
    assert_eq!(calls(), ["open ms-settings:bluetooth"]);
}

#[test]
fn a_connected_audio_device_gets_a_disconnect() {
    let mut v = popover(state(RadioState::On, vec![headset(true)]));
    key(&mut v, VK_TAB);
    key(&mut v, VK_TAB);
    assert_eq!(v.focus, Some(Target::Button(0)));
    key(&mut v, VK_RETURN);
    assert_eq!(calls(), ["disconnect hs"]);
}

#[test]
fn escape_closes_and_other_keys_do_nothing() {
    let mut v = with_a_headset();
    assert!(key(&mut v, VK_ESCAPE).close);
    let r = key(&mut v, 0x41);
    assert!(!r.close && !r.redraw);
    assert!(calls().is_empty());
}

#[test]
fn a_switch_that_cannot_be_pressed_is_skipped_by_the_keys() {
    for (radio, access) in [
        (RadioState::Disabled, Access::Allowed),
        (RadioState::Unknown, Access::Allowed),
        (RadioState::On, Access::Denied),
        (RadioState::Off, Access::Denied),
    ] {
        let mut v = popover(State {
            access,
            ..state(radio, vec![])
        });
        key(&mut v, VK_DOWN);
        assert_eq!(v.focus, Some(Target::Settings), "{radio:?} {access:?}");
    }
    let mut off = popover(state(RadioState::Off, vec![]));
    key(&mut off, VK_DOWN);
    assert_eq!(off.focus, Some(Target::Switch));
}

#[test]
fn a_failed_button_leads_to_settings_and_the_focus_follows_its_device() {
    let mut v = popover(state(RadioState::On, vec![headset(false)]));
    key(&mut v, VK_TAB);
    key(&mut v, VK_TAB);
    let mut failed = headset(false);
    failed.link = Link::Failed;
    publish(&mut v, state(RadioState::On, vec![failed]));
    assert_eq!(
        v.focus,
        Some(Target::Button(0)),
        "the focus stays on its device"
    );
    assert!(key(&mut v, VK_RETURN).close);
    assert_eq!(calls(), ["open ms-settings:bluetooth"]);
}

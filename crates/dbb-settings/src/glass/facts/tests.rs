use super::*;

#[test]
fn a_size_loop_a_minimise_and_a_hide_each_pause_until_they_end() {
    let mut f = Facts::default();
    assert!(!f.paused());

    assert!(f.apply(WindowMsg::EnterSizeMove));
    assert!(f.paused());
    assert!(!f.apply(WindowMsg::EnterSizeMove), "nothing changed");
    assert!(f.apply(WindowMsg::ExitSizeMove));
    assert!(!f.paused());

    assert!(f.apply(WindowMsg::Minimised(true)));
    assert!(f.paused());
    assert!(f.apply(WindowMsg::Minimised(false)));
    assert!(!f.paused());

    assert!(f.apply(WindowMsg::Shown(false)));
    assert!(f.paused());
    assert!(f.apply(WindowMsg::Shown(true)));
    assert!(!f.paused());
}

#[test]
fn the_causes_add_up() {
    let mut f = Facts::default();
    f.apply(WindowMsg::Minimised(true));
    f.apply(WindowMsg::EnterSizeMove);
    f.apply(WindowMsg::Minimised(false));
    assert!(f.paused(), "still in the size loop");
    f.apply(WindowMsg::ExitSizeMove);
    assert!(!f.paused());
}

#[test]
fn z_order_settings_and_power_messages_change_no_state() {
    let mut f = Facts::default();
    for msg in [
        WindowMsg::ZOrder,
        WindowMsg::SettingChange,
        WindowMsg::Power,
    ] {
        assert!(!f.apply(msg));
    }
    assert_eq!(f, Facts::default());
}

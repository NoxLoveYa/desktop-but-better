use super::*;
use crate::bluetooth::Button;

fn shown(v: &Bluetooth) -> bool {
    v.switch.shown(&v.state)
}

fn off() -> State {
    state(RadioState::Off, vec![])
}

#[test]
fn the_switch_shows_a_press_at_once_and_then_follows_the_radio() {
    let mut v = popover(off());
    assert!(!shown(&v));
    let r = click(&mut v, |l| l.switch);
    assert!(r.redraw && !r.close);
    assert_eq!(calls(), ["radio on"]);
    assert!(shown(&v), "on before the radio says so");
    // The radio agrees: the wish is spent, so a later change of the radio shows through.
    publish(&mut v, state(RadioState::On, vec![]));
    assert!(shown(&v));
    publish(&mut v, off());
    assert!(!shown(&v), "the radio decides again");
}

#[test]
fn a_second_press_while_the_radio_is_busy_turns_the_wish_round() {
    let mut v = popover(off());
    click(&mut v, |l| l.switch);
    click(&mut v, |l| l.switch);
    assert_eq!(calls(), ["radio on", "radio off"]);
    assert!(!shown(&v));
}

#[test]
fn a_refused_radio_snaps_the_switch_back() {
    // The request was not taken at all.
    let mut v = with_refused_radio(off());
    click(&mut v, |l| l.switch);
    assert!(!shown(&v));
    // The system refused later: `set_failed` grew.
    let mut v = popover(off());
    click(&mut v, |l| l.switch);
    assert!(shown(&v));
    let r = publish(
        &mut v,
        State {
            set_failed: 1,
            ..off()
        },
    );
    assert!(r.redraw, "the knob moves back");
    assert!(!shown(&v));
    // The next press works again, and a repeated count changes nothing.
    click(&mut v, |l| l.switch);
    assert!(shown(&v));
    publish(
        &mut v,
        State {
            set_failed: 1,
            access: Access::Allowed,
            ..off()
        },
    );
    assert!(shown(&v), "the same count is not a new refusal");
}

#[test]
fn a_wish_ends_when_the_radio_cannot_follow() {
    for radio in [RadioState::Disabled, RadioState::Unknown] {
        let mut v = popover(off());
        click(&mut v, |l| l.switch);
        publish(&mut v, state(radio, vec![]));
        assert!(!shown(&v), "{radio:?}");
    }
}

#[test]
fn the_switch_is_dead_when_the_system_denies_it_or_the_radio_is_not_switchable() {
    for (radio, access) in [
        (RadioState::Disabled, Access::Allowed),
        (RadioState::Off, Access::Denied),
        (RadioState::On, Access::Denied),
    ] {
        let mut v = popover(State {
            access,
            ..state(radio, vec![])
        });
        click(&mut v, |l| l.switch);
        assert!(calls().is_empty(), "{radio:?} {access:?}");
    }
}

#[test]
fn only_an_audio_device_with_an_endpoint_has_a_button() {
    let no_endpoint = Device {
        audio: false,
        ..device("hs2", "Old headset", Kind::Headphones, false)
    };
    let busy = Device {
        id: "hs3".into(),
        name: "Headset B".into(),
        link: Link::Connecting,
        ..headset(false)
    };
    let v = popover(state(
        RadioState::On,
        vec![mouse(), headset(false), no_endpoint, busy],
    ));
    // Connected first (the mouse), then by name.
    let has: Vec<bool> = v.layout.buttons.iter().map(Option::is_some).collect();
    let names: Vec<&str> = v.state.devices.iter().map(|d| d.name.as_str()).collect();
    assert_eq!(names, ["Mouse", "Headset", "Headset B", "Old headset"]);
    assert_eq!(has, [false, true, false, false]);
    assert_eq!(v.button(1), Some(Button::Connect));
    assert_eq!(v.button(0), None);
}

#[test]
fn a_click_on_the_button_asks_the_device_and_a_click_on_another_row_opens_settings() {
    let mut v = popover(state(RadioState::On, vec![headset(false), mouse()]));
    let r = click(&mut v, |l| l.buttons[1].unwrap());
    assert!(!r.close);
    assert_eq!(calls(), ["connect hs"]);
    // The audio row itself, away from its button, does nothing.
    let row = v.layout.rows[1];
    let r = click(&mut v, |_| IRect { w: 20, ..row });
    assert!(!r.close && !r.redraw);
    assert!(calls().is_empty());
    // A mouse has no connect: its row opens the Settings app.
    let r = click(&mut v, |l| l.rows[0]);
    assert!(r.close);
    assert_eq!(calls(), ["open ms-settings:bluetooth"]);
    let r = click(&mut v, |l| l.settings);
    assert!(r.close);
    assert_eq!(calls(), ["open ms-settings:bluetooth"]);
}

#[test]
fn a_failed_request_turns_the_button_into_settings_until_the_connection_changes() {
    let mut v = popover(state(RadioState::On, vec![headset(false)]));
    // The worker reports the failure, then the row is normal again.
    let mut failed = headset(false);
    failed.link = Link::Failed;
    assert!(publish(&mut v, state(RadioState::On, vec![failed])).redraw);
    assert_eq!(v.button(0), Some(Button::Settings));
    publish(&mut v, state(RadioState::On, vec![headset(false)]));
    assert_eq!(v.button(0), Some(Button::Settings), "remembered");
    let r = click(&mut v, |l| l.buttons[0].unwrap());
    assert!(r.close);
    assert_eq!(calls(), ["open ms-settings:bluetooth"]);
    // It connected some other way: the button is a Disconnect again.
    publish(&mut v, state(RadioState::On, vec![headset(true)]));
    assert_eq!(v.button(0), Some(Button::Disconnect));
}

#[test]
fn a_request_that_was_not_taken_counts_as_a_failure() {
    let mut v = with_refused_connect(state(RadioState::On, vec![headset(false)]));
    let r = click(&mut v, |l| l.buttons[0].unwrap());
    assert!(r.redraw && !r.close);
    assert_eq!(v.button(0), Some(Button::Settings));
    // A device that is gone is forgotten.
    publish(&mut v, state(RadioState::On, vec![]));
    publish(&mut v, state(RadioState::On, vec![headset(false)]));
    assert_eq!(v.button(0), Some(Button::Connect));
}

#[test]
fn a_state_that_did_not_change_costs_nothing_and_a_missing_adapter_closes() {
    let mut v = popover(state(RadioState::On, vec![headset(false)]));
    assert_eq!(v.external_changed(), Reply::IDLE);
    let mut connecting = headset(false);
    connecting.link = Link::Connecting;
    let r = publish(&mut v, state(RadioState::On, vec![connecting]));
    assert!(r.redraw && !r.close);
    assert_eq!(v.layout.buttons, [None], "no button while a request runs");
    let r = publish(&mut v, State::default());
    assert!(r.close);
}

#[test]
fn the_list_changing_resizes_the_popover_and_the_focus_follows_its_device() {
    let mut v = popover(state(RadioState::On, vec![headset(false)]));
    let before = v.layout.h;
    v.event(Event::Key(VK_TAB));
    v.event(Event::Key(VK_TAB));
    assert_eq!(v.focus, Some(Target::Button(0)));
    let other = Device {
        audio: true,
        ..device("a", "A first", Kind::Headphones, true)
    };
    assert!(publish(&mut v, state(RadioState::On, vec![headset(false), other])).redraw);
    assert!(v.layout.h > before);
    assert_eq!(
        v.focus,
        Some(Target::Button(1)),
        "the headset moved down one row"
    );
    publish(&mut v, state(RadioState::On, vec![]));
    assert_eq!(v.focus, None, "its device is gone");
    assert!(v.layout.status.is_some());
}

#[test]
fn a_click_needs_the_press_and_the_release_on_the_same_control() {
    let mut v = popover(state(RadioState::On, vec![headset(false)]));
    let (x, y) = screen(&v, v.layout.buttons[0].unwrap());
    v.event(Event::MouseDown {
        x,
        y,
        primary: true,
    });
    assert!(calls().is_empty(), "the click is the release");
    let (x2, y2) = screen(&v, v.layout.settings);
    let r = v.event(Event::MouseUp {
        x: x2,
        y: y2,
        primary: true,
    });
    assert!(!r.close && calls().is_empty(), "released elsewhere");
    // A secondary button never clicks.
    v.event(Event::MouseDown {
        x,
        y,
        primary: false,
    });
    v.event(Event::MouseUp {
        x,
        y,
        primary: false,
    });
    assert!(calls().is_empty());
}

#[test]
fn hover_marks_a_control_and_leaving_clears_it() {
    let mut v = popover(state(RadioState::On, vec![headset(false)]));
    let (x, y) = screen(&v, v.layout.switch);
    assert!(v.event(Event::MouseMove { x, y }).redraw);
    assert_eq!(v.hover, Some(Target::Switch));
    assert!(!v.event(Event::MouseMove { x, y }).redraw, "no change");
    assert!(v.event(Event::MouseMove { x: 0, y: 0 }).redraw);
    assert_eq!(v.hover, None);
}

#[test]
fn the_worker_is_told_when_the_popover_opens_and_closes() {
    let mut v = popover(off());
    v.opened();
    v.closed(CloseReason::Content);
    assert_eq!(calls(), ["open popover", "close popover"]);
}

#[test]
fn the_switch_state_machine_on_its_own() {
    let mut s = Switch::new(&off());
    assert!(!s.shown(&off()));
    assert!(s.press(&off()));
    assert!(s.shown(&off()));
    s.undo();
    assert!(!s.shown(&off()));
    assert!(!s.sync(&off()), "nothing asked, nothing changed");
    s.press(&off());
    assert!(s.sync(&state(RadioState::On, vec![])), "settled");
    // A refusal count that was already there when the switch was made is not news.
    let failed = State {
        set_failed: 3,
        ..off()
    };
    let mut s = Switch::new(&failed);
    s.press(&failed);
    assert!(!s.sync(&failed));
    assert!(s.shown(&failed));
}

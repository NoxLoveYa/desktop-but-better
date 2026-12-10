use dbb_win::bluetooth::{Device, Kind, Link};

use super::*;

fn device(connected: bool) -> Device {
    Device {
        id: "d".into(),
        name: "Headset".into(),
        kind: Kind::Headphones,
        connected,
        battery: None,
        audio: false,
        link: Link::Idle,
    }
}

fn state(radio: RadioState, devices: Vec<Device>) -> State {
    State {
        available: true,
        radio,
        devices,
        ..State::default()
    }
}

#[test]
fn no_adapter_means_no_item() {
    assert_eq!(glyph_for(&State::default()), None);
    let gone = State {
        radio: RadioState::On,
        ..State::default()
    };
    assert_eq!(glyph_for(&gone), None);
}

#[test]
fn the_glyph_follows_the_radio_and_the_connections() {
    use RadioState::*;
    for (radio, devices, want) in [
        (Off, vec![], Glyph::BluetoothOff),
        (Disabled, vec![], Glyph::BluetoothOff),
        (On, vec![], Glyph::Bluetooth),
        (On, vec![device(false)], Glyph::Bluetooth),
        (
            On,
            vec![device(false), device(true)],
            Glyph::BluetoothConnected,
        ),
        (Unknown, vec![], Glyph::Bluetooth),
        // The service does not answer: the last devices do not count as connected.
        (Unknown, vec![device(true)], Glyph::Bluetooth),
        (Off, vec![device(true)], Glyph::BluetoothOff),
    ] {
        assert_eq!(
            glyph_for(&state(radio, devices.clone())),
            Some(want),
            "{radio:?} {devices:?}"
        );
    }
}

fn named(name: &str, connected: bool) -> Device {
    Device {
        name: name.into(),
        id: name.into(),
        ..device(connected)
    }
}

#[test]
fn the_second_line_says_how_the_device_is() {
    let mut d = device(true);
    assert_eq!(detail(&d), "Connected");
    d.battery = Some(80);
    assert_eq!(detail(&d), "Connected \u{b7} 80 %");
    d.battery = Some(0);
    assert_eq!(detail(&d), "Connected \u{b7} 0 %");
    d.connected = false;
    assert_eq!(
        detail(&d),
        "Not connected",
        "a battery only shows while connected"
    );
    for (link, want) in [
        (Link::Connecting, "Connecting\u{2026}"),
        (Link::Disconnecting, "Disconnecting\u{2026}"),
        (Link::Failed, "Couldn't connect"),
    ] {
        d.link = link;
        assert_eq!(detail(&d), want);
    }
}

#[test]
fn an_empty_name_gets_the_kind_as_its_label() {
    let mut d = named("", false);
    for (kind, want) in [
        (Kind::Headphones, "Headphones"),
        (Kind::Keyboard, "Keyboard"),
        (Kind::Mouse, "Mouse"),
        (Kind::Gamepad, "Controller"),
        (Kind::Phone, "Phone"),
        (Kind::Other, "Bluetooth device"),
    ] {
        d.kind = kind;
        assert_eq!(device_label(&d), want);
    }
    d.name = "   ".into();
    assert_eq!(
        device_label(&d),
        "Bluetooth device",
        "blank counts as empty"
    );
    assert_eq!(device_label(&named("Buds", false)), "Buds");
}

#[test]
fn the_popover_lists_at_most_eight_devices_connected_first_then_by_name() {
    let mut devices: Vec<Device> = ["k", "B", "a", "J", "c", "i", "D", "h", "e", "G"]
        .iter()
        .map(|n| named(n, false))
        .collect();
    devices[0].connected = true; // "k"
    devices[9].connected = true; // "G"
    let shown = capped(state(RadioState::On, devices));
    let names: Vec<&str> = shown.devices.iter().map(|d| d.name.as_str()).collect();
    assert_eq!(names, ["G", "k", "a", "B", "c", "D", "e", "h"]);
    assert_eq!(shown.devices.len(), MAX_ROWS);
}

#[test]
fn no_device_is_listed_unless_the_radio_is_on() {
    for radio in [RadioState::Off, RadioState::Disabled, RadioState::Unknown] {
        let shown = capped(state(radio, vec![device(true)]));
        assert!(shown.devices.is_empty(), "{radio:?}");
    }
    assert_eq!(
        capped(state(RadioState::On, vec![device(true)]))
            .devices
            .len(),
        1
    );
}

#[test]
fn only_an_audio_device_with_an_endpoint_has_a_button() {
    let audio = |connected, link| Device {
        audio: true,
        link,
        ..device(connected)
    };
    assert_eq!(
        button_of(&device(false), false),
        None,
        "no endpoint, no button"
    );
    assert_eq!(button_of(&device(true), true), None);
    assert_eq!(
        button_of(&audio(false, Link::Idle), false),
        Some(Button::Connect)
    );
    assert_eq!(
        button_of(&audio(true, Link::Idle), false),
        Some(Button::Disconnect)
    );
    assert_eq!(button_of(&audio(false, Link::Connecting), false), None);
    assert_eq!(button_of(&audio(true, Link::Disconnecting), false), None);
    assert_eq!(
        button_of(&audio(false, Link::Failed), false),
        Some(Button::Settings)
    );
    assert_eq!(
        button_of(&audio(true, Link::Idle), true),
        Some(Button::Settings)
    );
    assert_eq!(Button::Settings.label(), "Settings\u{2026}");
    assert_eq!(Button::Connect.label(), "Connect");
    assert_eq!(Button::Disconnect.label(), "Disconnect");
}

#[test]
fn the_status_line_stands_where_there_is_nothing_to_list() {
    use Access::*;
    let with = |radio, access, devices| State {
        access,
        ..state(radio, devices)
    };
    for (s, want) in [
        (
            with(RadioState::Off, Allowed, vec![]),
            Some("Bluetooth is off"),
        ),
        (
            with(RadioState::Off, Unknown, vec![]),
            Some("Bluetooth is off"),
        ),
        (
            with(RadioState::Off, Denied, vec![]),
            Some("Turn on in Bluetooth settings"),
        ),
        (
            with(RadioState::Disabled, Allowed, vec![]),
            Some("Off (airplane mode)"),
        ),
        (
            with(RadioState::Unknown, Allowed, vec![]),
            Some("Waiting for Bluetooth\u{2026}"),
        ),
        (
            with(RadioState::On, Allowed, vec![]),
            Some("No paired devices"),
        ),
        (with(RadioState::On, Allowed, vec![device(false)]), None),
    ] {
        assert_eq!(status_line(&s), want, "{s:?}");
    }
}

#[test]
fn the_switch_works_only_when_the_radio_is_on_or_off_and_the_system_allows_it() {
    use Access::*;
    for (radio, access, want) in [
        (RadioState::On, Allowed, true),
        (RadioState::Off, Unknown, true),
        (RadioState::Off, Allowed, true),
        (RadioState::On, Denied, false),
        (RadioState::Off, Denied, false),
        (RadioState::Disabled, Allowed, false),
        (RadioState::Unknown, Allowed, false),
    ] {
        let s = State {
            access,
            ..state(radio, vec![])
        };
        assert_eq!(switch_enabled(&s), want, "{radio:?} {access:?}");
    }
    assert!(radio_on(&state(RadioState::On, vec![])));
    assert!(!radio_on(&state(RadioState::Unknown, vec![])));
}

#[test]
fn every_kind_has_its_own_glyph() {
    let glyphs = [
        Kind::Headphones,
        Kind::Keyboard,
        Kind::Mouse,
        Kind::Gamepad,
        Kind::Phone,
        Kind::Other,
    ]
    .map(kind_glyph);
    for (i, g) in glyphs.iter().enumerate() {
        assert!(!glyphs[..i].contains(g), "{g:?} twice");
    }
}

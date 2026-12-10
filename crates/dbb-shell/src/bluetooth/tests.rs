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

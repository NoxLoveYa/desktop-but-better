use super::super::audio::has_endpoints;
use super::super::battery::container_aqs;
use super::super::devices::aqs;
use super::super::model::{Detail, Model, Timing};
use super::super::radio::{access_of, state_of};
use super::super::state::is_le;
use super::*;
use windows::Devices::Radios::{RadioAccessStatus, RadioState as SystemState};

const SPEC: &str = include_str!("../../../../../docs/status-items-extra.md");

fn device(id: &str, name: &str, connected: bool) -> Device {
    Device {
        id: id.into(),
        name: name.into(),
        kind: Kind::Other,
        connected,
        battery: None,
        audio: false,
        link: Link::Idle,
    }
}

// --- kind_of --------------------------------------------------------------------------------------------------------

#[test]
fn a_classic_device_is_told_by_its_class_of_device() {
    assert_eq!(kind_of(Some(4), None, None), Kind::Headphones);
    assert_eq!(kind_of(Some(2), None, None), Kind::Phone);
    // Peripheral: minor bits 6..7 = 01 keyboard, 10 mouse; bits 2..5 = 0001 or 0010 gamepad.
    assert_eq!(kind_of(Some(5), Some(0b0100_0000), None), Kind::Keyboard);
    assert_eq!(kind_of(Some(5), Some(0b1000_0000), None), Kind::Mouse);
    assert_eq!(kind_of(Some(5), Some(0b0000_0100), None), Kind::Gamepad);
    assert_eq!(kind_of(Some(5), Some(0b0000_1000), None), Kind::Gamepad);
    assert_eq!(kind_of(Some(5), Some(0), None), Kind::Other);
    assert_eq!(kind_of(Some(5), None, None), Kind::Other);
    // A keyboard with a joystick bit is still a keyboard (the pointing bits win).
    assert_eq!(kind_of(Some(5), Some(0b0100_0100), None), Kind::Keyboard);
    assert_eq!(
        kind_of(Some(1), Some(0b0100_0000), None),
        Kind::Other,
        "a computer"
    );
}

#[test]
fn a_minor_class_without_its_two_low_bits_is_read_too() {
    assert_eq!(kind_of(Some(5), Some(0b01_0000), None), Kind::Keyboard);
    assert_eq!(kind_of(Some(5), Some(0b10_0000), None), Kind::Mouse);
    assert_eq!(kind_of(Some(5), Some(1), None), Kind::Gamepad);
    assert_eq!(kind_of(Some(5), Some(2), None), Kind::Gamepad);
}

#[test]
fn an_le_device_is_told_by_its_appearance() {
    assert_eq!(kind_of(None, None, Some(0x03C1)), Kind::Keyboard);
    assert_eq!(kind_of(None, None, Some(0x03C2)), Kind::Mouse);
    assert_eq!(kind_of(None, None, Some(0x03C3)), Kind::Gamepad);
    assert_eq!(
        kind_of(None, None, Some(0x03C4)),
        Kind::Gamepad,
        "an Xbox controller"
    );
    for appearance in [0x0940, 0x0941, 0x0942, 0x0943] {
        assert_eq!(kind_of(None, None, Some(appearance)), Kind::Headphones);
    }
    assert_eq!(kind_of(None, None, Some(0x0000)), Kind::Other);
    assert_eq!(kind_of(None, None, Some(0x0980)), Kind::Other);
    assert_eq!(kind_of(None, None, None), Kind::Other);
    // The class of device wins when both are known.
    assert_eq!(kind_of(Some(4), None, Some(0x03C2)), Kind::Headphones);
}

// --- the small pure parts -------------------------------------------------------------------------------------------

#[test]
fn a_battery_byte_is_zero_to_one_hundred_or_nothing() {
    assert_eq!(battery_of(0), Some(0));
    assert_eq!(battery_of(80), Some(80));
    assert_eq!(battery_of(100), Some(100));
    assert_eq!(battery_of(101), None);
    assert_eq!(battery_of(255), None);
    assert_eq!(battery_of(256), None, "not a byte");
    assert_eq!(battery_of(u32::MAX), None);
}

#[test]
fn a_name_loses_control_characters_and_is_capped() {
    assert_eq!(
        clean_name("  Alex's\tAirPods\r\n Pro "),
        "Alex's AirPods Pro"
    );
    assert_eq!(clean_name("a\u{0}b\u{7f}c"), "a b c");
    assert_eq!(clean_name(""), "");
    let long = "é".repeat(200);
    assert_eq!(clean_name(&long).chars().count(), MAX_NAME);
}

#[test]
fn the_rows_are_connected_first_then_by_name() {
    let mut list = vec![
        device("3", "zeta", false),
        device("2", "Beta", true),
        device("1", "alpha", false),
        device("4", "Alpha", true),
        device("0", "alpha", false),
    ];
    order(&mut list);
    let ids: Vec<_> = list.iter().map(|d| d.id.as_str()).collect();
    // Connected: Alpha, Beta. Then alpha (id 0 before 1), zeta.
    assert_eq!(ids, ["4", "2", "0", "1", "3"]);
}

#[test]
fn an_le_id_is_told_from_a_classic_one() {
    assert!(is_le("BluetoothLE#BluetoothLE00:11-aa:bb"));
    assert!(!is_le("Bluetooth#Bluetooth00:11-aa:bb"));
}

#[test]
fn the_system_values_map_to_ours() {
    assert_eq!(state_of(SystemState::On), RadioState::On);
    assert_eq!(state_of(SystemState::Off), RadioState::Off);
    assert_eq!(state_of(SystemState::Disabled), RadioState::Disabled);
    assert_eq!(state_of(SystemState::Unknown), RadioState::Unknown);
    assert_eq!(access_of(RadioAccessStatus::Allowed), Access::Allowed);
    assert_eq!(access_of(RadioAccessStatus::DeniedByUser), Access::Denied);
    assert_eq!(access_of(RadioAccessStatus::DeniedBySystem), Access::Denied);
    assert_eq!(access_of(RadioAccessStatus::Unspecified), Access::Unknown);
}

// --- the filter -----------------------------------------------------------------------------------------------------

/// The AQS of docs 5.2, as the spec's code block writes it, on one line.
fn spec_aqs() -> String {
    let from = SPEC
        .find("(System.Devices.Aep.ProtocolId:=")
        .expect("the AQS is in the spec");
    let tail = &SPEC[from..];
    let end = tail
        .find("Boolean#False")
        .expect("the spec's AQS ends with the clause")
        + "Boolean#False".len();
    tail[..end].split_whitespace().collect::<Vec<_>>().join(" ")
}

#[test]
fn the_filter_is_the_spec_s_and_starts_no_inquiry() {
    assert_eq!(aqs(), spec_aqs());
    let text = aqs();
    assert!(text.ends_with(
        "System.Devices.Aep.Bluetooth.IssueInquiry:=System.StructuredQueryType.Boolean#False"
    ));
    assert!(text.contains("System.Devices.Aep.IsPaired:=System.StructuredQueryType.Boolean#True"));
    assert!(text.contains("{e0cbf06c-cd8b-4647-bb8a-263b43f0f974}"));
    assert!(text.contains("{bb7bb05e-5972-42b5-94fc-76eaa7084d49}"));
    assert_eq!(
        container_aqs("{abc}"),
        "System.Devices.ContainerId:=\"{abc}\""
    );
}

#[test]
fn no_container_matches_nothing_and_a_device_without_one_has_no_audio() {
    assert_eq!(has_endpoints(&[]), Vec::<bool>::new());
    assert_eq!(has_endpoints(&[None]), [false]);
}

// --- the model ------------------------------------------------------------------------------------------------------

fn ready() -> Model {
    let mut m = Model::default();
    m.available = true;
    m.access = Access::Allowed;
    m.set_radio(RadioState::On);
    m
}

const TIMING: Timing = Timing {
    connect: Duration::from_secs(10),
    failed: Duration::from_secs(4),
    rebind_gap: Duration::from_secs(5),
};

#[test]
fn no_adapter_is_the_empty_state() {
    let mut m = ready();
    m.added(info("a", "Buds", true));
    assert_eq!(m.view().devices.len(), 1);
    m.set_missing();
    assert_eq!(m.view(), State::default());
}

#[test]
fn devices_are_listed_ordered_with_their_kind_and_clean_names() {
    let mut m = ready();
    m.added(info("b", "Zed\u{7}", false));
    m.added(Info {
        major: Some(5),
        minor: Some(0b1000_0000),
        ..info("c", "Mouse", true)
    });
    m.added(info("a", "Alpha", false));
    let view = m.view();
    let rows: Vec<_> = view
        .devices
        .iter()
        .map(|d| (d.name.as_str(), d.kind, d.connected))
        .collect();
    assert_eq!(
        rows,
        [
            ("Mouse", Kind::Mouse, true),
            ("Alpha", Kind::Headphones, false),
            ("Zed", Kind::Headphones, false)
        ]
    );
    assert!(view.any_connected());
}

#[test]
fn an_update_changes_only_what_it_carries_and_an_unknown_device_is_not_made() {
    let mut m = ready();
    m.added(info("a", "Buds", false));
    m.updated(Info {
        id: "a".into(),
        connected: Some(true),
        ..Info::default()
    });
    let d = &m.view().devices[0];
    assert!((d.connected, d.name.as_str(), d.kind) == (true, "Buds", Kind::Headphones));
    m.updated(info("ghost", "Ghost", true));
    assert_eq!(m.view().devices.len(), 1);
    m.removed("a");
    assert!(m.view().devices.is_empty());
}

#[test]
fn the_radio_going_off_drops_the_devices_and_their_connected_flags() {
    let mut m = ready();
    m.added(info("a", "Buds", true));
    assert!(m.view().any_connected());
    m.set_radio(RadioState::Off);
    let view = m.view();
    assert!(view.devices.is_empty() && !view.any_connected());
    // A late event of the stopped watcher is ignored.
    m.updated(info("a", "Buds", true));
    m.added(info("a", "Buds", true));
    assert!(m.view().devices.is_empty());
    // The state says so for every way the radio is not on.
    for radio in [RadioState::Disabled, RadioState::Unknown] {
        m.set_radio(radio);
        assert!(m.view().devices.is_empty());
    }
}

#[test]
fn a_battery_shows_only_while_the_popover_is_open_and_the_property_beats_gatt() {
    let mut m = ready();
    m.added(info("a", "Buds", true));
    m.set_battery("a", Some(70));
    assert_eq!(m.view().devices[0].battery, None, "the popover is closed");
    m.detailed = true;
    m.set_details(vec![Detail {
        id: "a".into(),
        audio: true,
        gatt: Some(55),
    }]);
    let d = &m.view().devices[0];
    assert_eq!((d.battery, d.audio), (Some(55), true));
    m.set_battery("a", Some(80));
    assert_eq!(m.view().devices[0].battery, Some(80));
    m.close();
    let view = m.view();
    assert!(!view.detailed);
    assert!(view.devices[0].battery.is_none() && !view.devices[0].audio);
}

#[test]
fn a_connect_is_possible_only_for_an_audio_device_in_the_other_state_with_the_popover_open() {
    let mut m = ready();
    m.added(info("a", "Buds", false));
    m.added(info("b", "Mouse", false));
    assert!(m.target("a", true).is_none(), "the popover is closed");
    m.detailed = true;
    m.set_details(vec![
        Detail {
            id: "a".into(),
            audio: true,
            gatt: None,
        },
        Detail {
            id: "b".into(),
            audio: false,
            gatt: None,
        },
    ]);
    assert!(m.target("a", true).is_some());
    assert!(m.target("a", false).is_none(), "already not connected");
    assert!(m.target("b", true).is_none(), "no audio endpoint");
    assert!(m.target("c", true).is_none(), "unknown");
    let now = Instant::now();
    m.begin("a", true, true, now, TIMING);
    assert!(m.target("a", true).is_none(), "one attempt at a time");
}

#[test]
fn an_attempt_connects_or_fails_at_the_deadline_and_the_failure_goes_after_a_while() {
    let t0 = Instant::now();
    let link = |m: &Model| m.view().devices[0].link;
    let mut m = ready();
    m.added(info("a", "Buds", false));
    m.detailed = true;
    m.begin("a", true, true, t0, TIMING);
    assert_eq!(link(&m), Link::Connecting);
    assert_eq!(m.next_deadline(), Some(t0 + Duration::from_secs(10)));
    m.settle(t0 + Duration::from_secs(9), TIMING);
    assert_eq!(link(&m), Link::Connecting, "before the deadline");
    let late = t0 + Duration::from_secs(10);
    m.settle(late, TIMING);
    assert_eq!(link(&m), Link::Failed);
    assert_eq!(m.next_deadline(), Some(late + Duration::from_secs(4)));
    m.settle(late + Duration::from_secs(3), TIMING);
    assert_eq!(link(&m), Link::Failed);
    m.settle(late + Duration::from_secs(4), TIMING);
    assert_eq!(link(&m), Link::Idle);
    assert_eq!(m.next_deadline(), None);
}

#[test]
fn an_attempt_ends_when_the_connection_flips_and_a_refusal_fails_at_once() {
    let t0 = Instant::now();
    let mut m = ready();
    m.added(info("a", "Buds", false));
    m.detailed = true;
    m.begin("a", true, true, t0, TIMING);
    m.updated(Info {
        id: "a".into(),
        connected: Some(true),
        ..Info::default()
    });
    m.settle(t0, TIMING);
    assert_eq!(m.view().devices[0].link, Link::Idle);
    // A disconnect shows as disconnecting, and a refused one as failed.
    m.begin("a", false, true, t0, TIMING);
    assert_eq!(m.view().devices[0].link, Link::Disconnecting);
    m.begin("a", false, false, t0, TIMING);
    assert_eq!(m.view().devices[0].link, Link::Failed);
    assert_eq!(m.next_deadline(), Some(t0 + Duration::from_secs(4)));
    // The popover closing drops it.
    m.close();
    assert_eq!(m.view().devices[0].link, Link::Idle);
}

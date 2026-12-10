use super::*;

use DeviceFlow::{Capture, Render};

fn kinds_of(flow: DeviceFlow) -> Vec<DeviceKind> {
    (0..=10).map(|f| kind_of(flow, Some(f), None)).collect()
}

#[test]
fn every_render_form_factor_has_its_kind() {
    assert_eq!(
        kinds_of(Render),
        [
            DeviceKind::Remote,     // 0 RemoteNetworkDevice
            DeviceKind::Speakers,   // 1 Speakers
            DeviceKind::Speakers,   // 2 LineLevel
            DeviceKind::Headphones, // 3 Headphones
            DeviceKind::Unknown,    // 4 Microphone: not a render factor
            DeviceKind::Headset,    // 5 Headset
            DeviceKind::Headset,    // 6 Handset
            DeviceKind::Digital,    // 7 UnknownDigitalPassthrough
            DeviceKind::Digital,    // 8 SPDIF
            DeviceKind::Display,    // 9 DigitalAudioDisplayDevice
            DeviceKind::Unknown,    // 10 UnknownFormFactor
        ]
    );
    assert_eq!(kind_of(Render, None, None), DeviceKind::Unknown);
    assert_eq!(kind_of(Render, Some(11), None), DeviceKind::Unknown);
}

#[test]
fn every_capture_form_factor_has_its_kind() {
    assert_eq!(
        kinds_of(Capture),
        [
            DeviceKind::Remote,     // 0 RemoteNetworkDevice
            DeviceKind::Unknown,    // 1 Speakers: not a capture factor
            DeviceKind::Unknown,    // 2 LineLevel: a "Line In" is not a speaker
            DeviceKind::Unknown,    // 3 Headphones: not a capture factor
            DeviceKind::Microphone, // 4 Microphone
            DeviceKind::Headset,    // 5 Headset
            DeviceKind::Headset,    // 6 Handset
            DeviceKind::Digital,    // 7 UnknownDigitalPassthrough
            DeviceKind::Digital,    // 8 SPDIF
            DeviceKind::Unknown,    // 9 DigitalAudioDisplayDevice: not a capture factor
            DeviceKind::Unknown,    // 10 UnknownFormFactor ("Stereo Mix")
        ]
    );
    assert_eq!(kind_of(Capture, None, None), DeviceKind::Unknown);
    assert_eq!(kind_of(Capture, Some(11), None), DeviceKind::Unknown);
}

#[test]
fn a_root_or_swd_enumerated_device_is_virtual_whatever_its_form_factor() {
    for flow in [Render, Capture] {
        for e in ["ROOT", " root ", "SWD", "swd"] {
            for f in [
                None,
                Some(1),
                Some(2),
                Some(3),
                Some(4),
                Some(5),
                Some(9),
                Some(10),
            ] {
                assert_eq!(
                    kind_of(flow, f, Some(e)),
                    DeviceKind::Virtual,
                    "{flow:?} {f:?} {e}"
                );
            }
        }
    }
}

#[test]
fn the_other_enumerators_keep_the_form_factor() {
    for e in ["BTHENUM", "BTHHFENUM", "BTHLEDEVICE", "USB", "HDAUDIO", ""] {
        assert_eq!(
            kind_of(Render, Some(5), Some(e)),
            DeviceKind::Headset,
            "{e}"
        );
        assert_eq!(
            kind_of(Render, Some(9), Some(e)),
            DeviceKind::Display,
            "{e}"
        );
        assert_eq!(
            kind_of(Capture, Some(4), Some(e)),
            DeviceKind::Microphone,
            "{e}"
        );
        assert_eq!(
            kind_of(Capture, Some(5), Some(e)),
            DeviceKind::Headset,
            "{e}"
        );
        assert_eq!(kind_of(Render, None, Some(e)), DeviceKind::Unknown, "{e}");
        assert_eq!(kind_of(Capture, None, Some(e)), DeviceKind::Unknown, "{e}");
    }
}

#[test]
fn the_kinds_sort_in_the_popover_order() {
    let mut kinds = [
        DeviceKind::Unknown,
        DeviceKind::Virtual,
        DeviceKind::Remote,
        DeviceKind::Digital,
        DeviceKind::Display,
        DeviceKind::Speakers,
        DeviceKind::Headphones,
        DeviceKind::Microphone,
        DeviceKind::Headset,
    ];
    kinds.sort();
    assert_eq!(kinds.first(), Some(&DeviceKind::Headset));
    assert_eq!(kinds.get(1), Some(&DeviceKind::Microphone));
    assert_eq!(kinds.last(), Some(&DeviceKind::Unknown));
}

fn label(desc: Option<&str>, adapter: Option<&str>, friendly: &str) -> (String, Option<String>) {
    label_of(desc, adapter, friendly)
}

#[test]
fn both_parts_present_are_used_as_they_are() {
    assert_eq!(
        label(
            Some("Headphones"),
            Some("Arctis Nova 7"),
            "Headphones (Arctis Nova 7)"
        ),
        ("Headphones".into(), Some("Arctis Nova 7".into()))
    );
    // A renamed device: the user's name wins over the friendly name.
    assert_eq!(
        label(
            Some("Desk speakers"),
            Some("Realtek(R) Audio"),
            "Desk speakers (Realtek(R) Audio)"
        ),
        ("Desk speakers".into(), Some("Realtek(R) Audio".into()))
    );
}

#[test]
fn a_missing_part_comes_from_the_friendly_name() {
    let friendly = "LG ULTRAGEAR (NVIDIA High Definition Audio)";
    assert_eq!(
        label(None, None, friendly),
        (
            "LG ULTRAGEAR".into(),
            Some("NVIDIA High Definition Audio".into())
        )
    );
    assert_eq!(
        label(Some("Monitor"), None, friendly),
        (
            "Monitor".into(),
            Some("NVIDIA High Definition Audio".into())
        )
    );
    assert_eq!(
        label(None, Some("Own adapter"), friendly),
        ("LG ULTRAGEAR".into(), Some("Own adapter".into()))
    );
    // Empty and blank parts count as missing.
    assert_eq!(
        label(Some("  "), Some(""), friendly),
        (
            "LG ULTRAGEAR".into(),
            Some("NVIDIA High Definition Audio".into())
        )
    );
}

#[test]
fn the_split_is_at_the_last_bracket_pair() {
    assert_eq!(
        label(None, None, "Speakers (Realtek(R) Audio)"),
        ("Speakers".into(), Some("Realtek(R) Audio".into()))
    );
    // Nested brackets with a space before each: the last pair wins, the rest stays in the main text.
    assert_eq!(
        label(None, None, "Headset (Arctis (Nova 7))"),
        ("Headset (Arctis".into(), Some("Nova 7)".into()))
    );
}

#[test]
fn a_name_that_does_not_split_stays_whole() {
    for friendly in [
        "Steam Streaming Speakers",
        "CABLE Input",
        "Speakers (",
        " (Only)",
        "A ()",
    ] {
        let (main, dimmed) = label(None, None, friendly);
        assert_eq!(main, friendly.trim(), "{friendly}");
        assert_eq!(dimmed, None, "{friendly}");
    }
    assert_eq!(
        label(Some("Cable"), None, "CABLE Input"),
        ("Cable".into(), None)
    );
}

#[test]
fn a_device_event_belongs_to_the_side_of_its_endpoint() {
    assert!(belongs(Some(Capture), false, Capture));
    assert!(
        !belongs(Some(Render), true, Capture),
        "a render event is not the capture worker's"
    );
    assert!(!belongs(Some(Capture), true, Render));
    assert!(belongs(Some(Render), false, Render));
}

#[test]
fn a_gone_endpoint_belongs_to_the_worker_that_listed_it() {
    assert!(belongs(None, true, Capture));
    assert!(
        !belongs(None, false, Capture),
        "never listed: some other flow's device"
    );
    assert!(belongs(None, true, Render));
}

use std::mem::size_of;

use windows::Win32::{Devices::Display::DISPLAYCONFIG_DEVICE_INFO_HEADER, Foundation::LUID};

use super::*;

#[test]
fn structure_sizes_match_the_headers() {
    assert_eq!(size_of::<DISPLAYCONFIG_DEVICE_INFO_HEADER>(), 20);
    assert_eq!(size_of::<AdvancedColorInfo2>(), 36);
    assert_eq!(size_of::<AdvancedColorInfo>(), 32);
    assert_eq!(size_of::<SetState>(), 24);
}

const SUPPORTED: u32 = 1 << 4;
const LIMITED: u32 = 1 << 3;
const USER_ENABLED: u32 = 1 << 5;

#[test]
fn info2_without_hdr_support_has_no_toggle() {
    // Wide colour alone is not HDR.
    assert_eq!(decode_info2(0, 0), Hdr::Unsupported);
    assert_eq!(decode_info2(1 | (1 << 6) | (1 << 7), 1), Hdr::Unsupported);
}

#[test]
fn info2_off_on_and_not_active() {
    assert_eq!(decode_info2(SUPPORTED, 0), Hdr::Off);
    assert_eq!(
        decode_info2(SUPPORTED | USER_ENABLED | 1 | 2, COLOR_MODE_HDR),
        Hdr::On { active: true }
    );
    // The user switched HDR on, the display is not in HDR mode: "Not active".
    assert_eq!(
        decode_info2(SUPPORTED | USER_ENABLED, 0),
        Hdr::On { active: false }
    );
    assert_eq!(
        decode_info2(SUPPORTED | USER_ENABLED, 1),
        Hdr::On { active: false }
    );
}

#[test]
fn info2_limited_by_policy_disables_the_toggle() {
    assert_eq!(decode_info2(SUPPORTED | LIMITED, 0), Hdr::Limited);
    assert_eq!(
        decode_info2(SUPPORTED | LIMITED | USER_ENABLED, COLOR_MODE_HDR),
        Hdr::Limited
    );
    // A limit on a display that cannot do HDR shows no toggle at all.
    assert_eq!(decode_info2(LIMITED, 0), Hdr::Unsupported);
}

#[test]
fn legacy_supported_and_enabled() {
    assert_eq!(decode_legacy(0), Hdr::Unsupported);
    assert_eq!(decode_legacy(1), Hdr::Off);
    assert_eq!(decode_legacy(1 | 2), Hdr::On { active: true });
    // Enabled without support is not a toggle.
    assert_eq!(decode_legacy(2), Hdr::Unsupported);
}

#[test]
fn legacy_wide_color_enforced_is_not_hdr() {
    assert_eq!(decode_legacy(1 | 4), Hdr::Unsupported);
    assert_eq!(decode_legacy(1 | 2 | 4), Hdr::Unsupported);
}

#[test]
fn legacy_force_disabled_limits_the_toggle() {
    assert_eq!(decode_legacy(1 | 8), Hdr::Limited);
}

#[test]
fn target_key_round_trips_the_luid() {
    let luid = LUID {
        LowPart: 0xABCD_0001,
        HighPart: -2,
    };
    let target = target_of(luid, 4357);
    assert_eq!(target.adapter, (0xABCD_0001, -2));
    assert_eq!(target.id, 4357);
    let back = luid_of(target);
    assert_eq!((back.LowPart, back.HighPart), (0xABCD_0001, -2));
}

#[test]
fn header_carries_the_size_and_the_target() {
    let target = target_of(
        LUID {
            LowPart: 7,
            HighPart: 0,
        },
        9,
    );
    let h = header::<SetState>(SET_HDR_STATE, target);
    assert_eq!(h.r#type.0, 16);
    assert_eq!(h.size, 24);
    assert_eq!(h.adapterId.LowPart, 7);
    assert_eq!(h.id, 9);
    assert_eq!(
        header::<AdvancedColorInfo2>(GET_ADVANCED_COLOR_INFO_2, target).size,
        36
    );
}

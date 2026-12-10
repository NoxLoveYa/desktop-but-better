use super::*;

#[test]
fn unlock_and_reconnect_retry_a_failed_source_and_a_lock_does_not() {
    for event in [1, 3, 5, 8] {
        assert!(is_retry_event(event), "{event}");
    }
    // 7 is the lock (WTS_SESSION_LOCK), 2 the console disconnect, 4 the remote disconnect, 6 the logoff.
    for event in [0, 2, 4, 6, 7, 9] {
        assert!(!is_retry_event(event), "{event}");
    }
}

#[test]
fn the_energy_saver_value_comes_from_the_notification_data() {
    assert_eq!(
        energy_saver_from(&GUID_POWER_SAVING_STATUS, &1u32.to_le_bytes()),
        Some(true)
    );
    assert_eq!(
        energy_saver_from(&GUID_POWER_SAVING_STATUS, &0u32.to_le_bytes()),
        Some(false)
    );
    assert_eq!(
        energy_saver_from(&GUID_POWER_SAVING_STATUS, &[1]),
        None,
        "a payload that is too short says nothing"
    );
    assert_eq!(
        energy_saver_from(&GUID::from_u128(7), &1u32.to_le_bytes()),
        None,
        "another setting"
    );
    // SAFETY: a null pointer is allowed by the contract.
    assert_eq!(unsafe { energy_saver_of(0) }, None);
}

#[test]
fn the_displays_state_comes_from_the_notification_data() {
    let g = GUID_CONSOLE_DISPLAY_STATE;
    // 0 off, 1 on, 2 dimmed: only a dark display is off.
    for (value, on) in [(0u32, false), (1, true), (2, true)] {
        assert_eq!(
            displays_on_from(&g, &value.to_le_bytes()),
            Some(on),
            "{value}"
        );
    }
    assert_eq!(
        displays_on_from(&g, &[1]),
        None,
        "a payload that is too short"
    );
    assert_eq!(
        displays_on_from(&GUID_POWER_SAVING_STATUS, &1u32.to_le_bytes()),
        None,
        "another setting"
    );
    assert_eq!(
        energy_saver_from(&g, &1u32.to_le_bytes()),
        None,
        "the displays are not the energy saver"
    );
    assert!(!is_battery_setting(&g));
    // SAFETY: a null pointer is allowed by the contract.
    assert_eq!(unsafe { displays_on_of(0) }, None);
    assert_eq!(
        (g.data1, g.data2, g.data3, g.data4),
        (
            0x6FE69556,
            0x704A,
            0x47A0,
            [0x8F, 0x24, 0xC2, 0x8D, 0x93, 0x6F, 0xDA, 0x47]
        )
    );
}

#[test]
fn the_battery_settings_are_the_level_and_the_source_and_nothing_else() {
    assert!(
        is_battery_setting(&GUID_BATTERY_PERCENTAGE_REMAINING)
            && is_battery_setting(&GUID_ACDC_POWER_SOURCE)
    );
    assert!(
        !is_battery_setting(&GUID_POWER_SAVING_STATUS),
        "the energy saver has its own path (and registration)"
    );
    assert!(!is_battery_setting(&GUID::from_u128(7)));
    // SAFETY: a null pointer is allowed by the contract.
    assert!(!unsafe { battery_setting_of(0) });
    let (a, b) = (GUID_BATTERY_PERCENTAGE_REMAINING, GUID_ACDC_POWER_SOURCE);
    assert_eq!(
        (a.data1, a.data2, a.data3, a.data4),
        (
            0xA7AD8041,
            0xB45A,
            0x4CAE,
            [0x87, 0xA3, 0xEE, 0xCB, 0xB4, 0x68, 0xA9, 0xE1]
        )
    );
    assert_eq!(
        (b.data1, b.data2, b.data3, b.data4),
        (
            0x5D3E9A59,
            0xE9D5,
            0x4B00,
            [0xA6, 0xBD, 0xFF, 0x34, 0xFF, 0x51, 0x65, 0x48]
        )
    );
}

#[test]
fn a_real_broadcast_structure_is_classified_by_its_guid() {
    // Build the structure the way the system does: header, then the payload. A `Vec<u32>` keeps it aligned.
    let size = std::mem::size_of::<POWERBROADCAST_SETTING>() + 4;
    let mut buffer = vec![0u32; size.div_ceil(4) + 1];
    let setting = buffer.as_mut_ptr().cast::<POWERBROADCAST_SETTING>();
    // SAFETY: the buffer is large and aligned enough for the header and 4 payload bytes after it.
    unsafe {
        (*setting).PowerSetting = GUID_BATTERY_PERCENTAGE_REMAINING;
        (*setting).DataLength = 4;
        std::ptr::addr_of_mut!((*setting).Data)
            .cast::<u32>()
            .write_unaligned(83);
        assert!(battery_setting_of(setting as isize));
        assert_eq!(
            energy_saver_of(setting as isize),
            None,
            "the level is not the energy saver"
        );
        (*setting).PowerSetting = GUID_POWER_SAVING_STATUS;
        std::ptr::addr_of_mut!((*setting).Data)
            .cast::<u32>()
            .write_unaligned(1);
        assert!(!battery_setting_of(setting as isize));
        assert_eq!(energy_saver_of(setting as isize), Some(true));
    }
}

#[test]
fn sleep_and_wake_are_told_apart_from_the_other_power_events() {
    assert_eq!(sleep_change(PBT_APMSUSPEND), Some(false));
    assert_eq!(sleep_change(PBT_APMRESUMEAUTOMATIC), Some(true));
    assert_eq!(sleep_change(PBT_APMRESUMESUSPEND), Some(true));
    assert_eq!(sleep_change(PBT_POWERSETTINGCHANGE), None);
    assert_eq!(sleep_change(0x000A), None, "PBT_APMPOWERSTATUSCHANGE");
}

#[test]
fn the_energy_saver_guid_is_the_documented_one() {
    let g = GUID_POWER_SAVING_STATUS;
    assert_eq!((g.data1, g.data2, g.data3), (0xE00958C0, 0xC213, 0x4ACE));
    assert_eq!(g.data4, [0xAC, 0x77, 0xFE, 0xCC, 0xED, 0x2E, 0xEE, 0xA5]);
}

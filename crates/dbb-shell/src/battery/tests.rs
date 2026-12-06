use super::*;

/// A laptop's status: present, `percent`, on the battery unless `ac`.
fn laptop(percent: u8, ac: bool, charging: bool) -> Status {
    Status {
        present: true,
        percent: Some(percent),
        ac_online: Some(ac),
        charging,
        ..Status::default()
    }
}

#[test]
fn a_desktop_has_no_item() {
    assert_eq!(item_for(&Status::default()), None);
    assert_eq!(
        item_for(&Status {
            present: false,
            percent: Some(80),
            ac_online: Some(true),
            ..Status::default()
        }),
        None
    );
    assert_eq!(glyph_for(&Status::default()), None);
}

#[test]
fn a_battery_with_an_unknown_level_has_no_item() {
    assert_eq!(
        item_for(&Status {
            present: true,
            percent: None,
            ..Status::default()
        }),
        None
    );
}

#[test]
fn the_fill_follows_the_level_in_fifths() {
    let on_battery = |p| glyph_for(&laptop(p, false, false)).unwrap();
    assert_eq!(on_battery(100), Glyph::Battery5);
    assert_eq!(
        (on_battery(81), on_battery(80)),
        (Glyph::Battery5, Glyph::Battery4)
    );
    assert_eq!(
        (on_battery(61), on_battery(60)),
        (Glyph::Battery4, Glyph::Battery3)
    );
    assert_eq!(
        (on_battery(41), on_battery(40)),
        (Glyph::Battery3, Glyph::Battery2)
    );
    assert_eq!(
        (on_battery(21), on_battery(20)),
        (Glyph::Battery2, Glyph::Battery1)
    );
    assert_eq!(
        on_battery(11),
        Glyph::Battery1,
        "low: down to the first fifth"
    );
}

#[test]
fn at_ten_percent_and_under_the_alert_glyph_replaces_the_last_fifth() {
    let on_battery = |p| glyph_for(&laptop(p, false, false)).unwrap();
    assert_eq!(
        (on_battery(10), on_battery(5), on_battery(0)),
        (
            Glyph::BatteryCritical,
            Glyph::BatteryCritical,
            Glyph::BatteryCritical
        )
    );
    assert_eq!(on_battery(CRITICAL_PERCENT + 1), Glyph::Battery1);
}

#[test]
fn charging_shows_the_bolt_at_the_level_even_when_low() {
    let charging = |p| glyph_for(&laptop(p, true, true)).unwrap();
    assert_eq!(
        charging(4),
        Glyph::BatteryCharging1,
        "a charging battery is not an alert"
    );
    assert_eq!(
        (charging(35), charging(55), charging(75), charging(100)),
        (
            Glyph::BatteryCharging2,
            Glyph::BatteryCharging3,
            Glyph::BatteryCharging4,
            Glyph::BatteryCharging5
        )
    );
    // Charging without a known power source (the flag is enough).
    assert_eq!(
        glyph_for(&Status {
            ac_online: None,
            ..laptop(50, true, true)
        }),
        Some(Glyph::BatteryCharging3)
    );
}

#[test]
fn on_mains_power_and_not_charging_shows_the_plug() {
    assert_eq!(
        glyph_for(&laptop(100, true, false)),
        Some(Glyph::BatteryPlugged)
    );
    assert_eq!(
        glyph_for(&laptop(7, true, false)),
        Some(Glyph::BatteryPlugged),
        "plugged in beats the alert"
    );
    assert_eq!(
        glyph_for(&laptop(50, false, false)),
        Some(Glyph::Battery3),
        "an unknown source is the battery"
    );
    assert_eq!(
        glyph_for(&Status {
            ac_online: None,
            ..laptop(50, false, false)
        }),
        Some(Glyph::Battery3)
    );
}

#[test]
fn the_item_carries_the_percentage_text() {
    let item = item_for(&laptop(83, false, false)).unwrap();
    assert_eq!((item.glyph, item.text.as_str()), (Glyph::Battery5, "83%"));
    assert_eq!(item_for(&laptop(0, false, false)).unwrap().text, "0%");
    assert_eq!(item_for(&laptop(100, true, false)).unwrap().text, "100%");
}

#[test]
fn the_time_is_rounded_to_the_minute() {
    assert_eq!(duration(11_520), "3 h 12 min");
    assert_eq!(duration(3_600), "1 h");
    assert_eq!(duration(2_700), "45 min");
    assert_eq!(duration(60), "1 min");
    assert_eq!(duration(89), "1 min");
    assert_eq!(duration(90), "2 min", "half a minute rounds up");
    assert_eq!(duration(29), "less than a minute");
    assert_eq!(duration(0), "less than a minute");
    assert_eq!(
        duration(3_599),
        "1 h",
        "59 min 59 s is the next hour, not 60 min"
    );
    assert_eq!(
        duration(u32::MAX - 1),
        "1193046 h 28 min",
        "no overflow on a silly value"
    );
}

#[test]
fn the_detail_says_the_state_and_the_time_when_known() {
    let mut s = laptop(83, false, false);
    assert_eq!(detail(&s), "On battery");
    s.seconds_left = Some(11_520);
    assert_eq!(detail(&s), "On battery · 3 h 12 min left");
    let charging = laptop(40, true, true);
    assert_eq!(detail(&charging), "Charging");
    assert_eq!(detail(&laptop(100, true, true)), "Fully charged");
    assert_eq!(
        detail(&laptop(100, true, false)),
        "Fully charged · Plugged in"
    );
    assert_eq!(
        detail(&laptop(80, true, false)),
        "Plugged in · Not charging"
    );
    // Mains power wins over a time that was left over from the battery.
    let plugged = Status {
        seconds_left: Some(600),
        ..laptop(80, true, false)
    };
    assert!(!detail(&plugged).contains("left"));
}

#[test]
fn the_title_is_the_level() {
    assert_eq!(title(&laptop(83, false, false)), "83%");
    assert_eq!(
        title(&Status {
            present: true,
            ..Status::default()
        }),
        "Battery"
    );
}

#[test]
fn the_power_notifications_run_only_for_an_item_on_a_machine_with_a_battery() {
    assert!(listens(true, &laptop(50, false, false)));
    assert!(
        !listens(false, &laptop(50, false, false)),
        "the item is off"
    );
    assert!(!listens(true, &Status::default()), "a desktop");
    assert!(
        listens(
            true,
            &Status {
                percent: None,
                ..laptop(50, false, false)
            }
        ),
        "a battery of unknown level stays followed"
    );
}

#[test]
fn mode_zero_and_the_saver_row_share_a_name() {
    assert_eq!(mode_label(Mode::BatterySaver), "Energy saver");
}

#[test]
fn every_power_mode_has_its_own_label() {
    let all = [
        Mode::BatterySaver,
        Mode::BetterBattery,
        Mode::Balanced,
        Mode::HighPerformance,
        Mode::MaxPerformance,
        Mode::GameMode,
        Mode::MixedReality,
    ];
    let labels: std::collections::HashSet<_> = all.iter().map(|m| mode_label(*m)).collect();
    assert_eq!(labels.len(), all.len());
    assert_eq!(mode_label(Mode::Balanced), "Balanced");
    assert_eq!((saver_label(true), saver_label(false)), ("On", "Off"));
}

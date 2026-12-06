use super::*;

#[test]
fn a_desktop_has_no_battery_and_an_unknown_state_hides_the_item_too() {
    // BatteryFlag 128: no system battery (a desktop); 255: the system cannot tell.
    assert!(!Status::from_raw(1, 128, 255, 0, LIFE_TIME_UNKNOWN).present);
    assert!(!Status::from_raw(255, 255, 255, 0, LIFE_TIME_UNKNOWN).present);
    // High, low, critical and charging are all "a battery".
    for flag in [1, 2, 4, 8, 9] {
        assert!(
            Status::from_raw(1, flag, 50, 0, LIFE_TIME_UNKNOWN).present,
            "{flag}"
        );
    }
}

#[test]
fn a_ups_is_no_battery_item() {
    assert!(system_battery(true, false), "a laptop battery");
    assert!(!system_battery(false, false), "no system battery");
    assert!(
        !system_battery(true, true),
        "short-term batteries are a UPS"
    );
    assert!(!system_battery(false, true));
}

#[test]
fn the_fields_are_decoded() {
    let s = Status::from_raw(0, 1, 83, 0, 11_520);
    assert_eq!(
        (
            s.present,
            s.percent,
            s.ac_online,
            s.charging,
            s.seconds_left,
            s.energy_saver,
            s.mode
        ),
        (
            true,
            Some(83),
            Some(false),
            false,
            Some(11_520),
            false,
            None
        )
    );
    let s = Status::from_raw(1, 9, 40, 1, LIFE_TIME_UNKNOWN);
    assert_eq!(
        (s.ac_online, s.charging, s.seconds_left, s.energy_saver),
        (Some(true), true, None, true)
    );
    assert_eq!(
        Status::from_raw(255, 1, 50, 0, 0).ac_online,
        None,
        "the power source is unknown"
    );
    assert_eq!(
        Status::from_raw(0, 1, 255, 0, 0).percent,
        None,
        "the level is unknown"
    );
    assert_eq!(
        Status::from_raw(0, 1, 101, 0, 0).percent,
        None,
        "past 100 is no level"
    );
    assert_eq!(Status::from_raw(0, 1, 100, 0, 0).percent, Some(100));
    assert!(
        !Status::from_raw(0, 255, 50, 0, 0).charging,
        "an unknown flag is not charging"
    );
}

#[test]
fn the_effective_power_modes_are_the_documented_values() {
    use Mode::*;
    let all = [
        BatterySaver,
        BetterBattery,
        Balanced,
        HighPerformance,
        MaxPerformance,
        GameMode,
        MixedReality,
    ];
    for (i, m) in all.into_iter().enumerate() {
        assert_eq!(Mode::from_raw(i as i32), Some(m));
    }
    assert_eq!((Mode::from_raw(7), Mode::from_raw(-1)), (None, None));
    // The `windows` crate's own constants agree.
    assert_eq!(
        windows::Win32::System::Power::EffectivePowerModeBalanced.0,
        2
    );
    assert_eq!(
        windows::Win32::System::Power::EffectivePowerModeGameMode.0,
        5
    );
}

/// One test for everything that touches the statics (tests run in parallel threads).
#[test]
fn a_callback_of_an_older_generation_changes_nothing() {
    let first = next_generation();
    assert_eq!(mode(), None, "a new generation knows no mode");
    assert!(store_mode(first, 2));
    assert_eq!(mode(), Some(Mode::Balanced));
    // `stop` (or a second `start`) opens the next generation: the first one's late callback is ignored.
    let second = next_generation();
    assert!(second > first);
    assert_eq!(mode(), None, "the mode of the old registration is gone");
    assert!(!store_mode(first, 3), "a stale callback does not write");
    assert_eq!(mode(), None);
    assert!(store_mode(second, 3));
    assert_eq!(mode(), Some(Mode::HighPerformance));
    // An unknown value is stored as "unknown", not as another mode.
    assert!(store_mode(second, 99));
    assert_eq!(mode(), None);
    // A callback that does not carry the current generation does not notify either.
    fn must_not_run() {
        panic!("a stale callback notified");
    }
    *NOTIFY.lock().unwrap() = Some(must_not_run);
    // SAFETY: the callback's own signature; the context is a generation number.
    unsafe { on_mode(EFFECTIVE_POWER_MODE(2), first as usize as *const c_void) };
    *NOTIFY.lock().unwrap() = None;
    // `stop` without a registration is harmless.
    stop();
    assert_eq!(mode(), None);
}

/// With the real system: `cargo test -p dbb-win reads_the_power_state_of_this_machine -- --ignored --nocapture`.
#[test]
#[ignore = "reads the real machine; the mode arrives from a system thread"]
fn reads_the_power_state_of_this_machine() {
    use std::sync::atomic::AtomicU32;
    static CALLS: AtomicU32 = AtomicU32::new(0);
    fn count() {
        CALLS.fetch_add(1, Ordering::SeqCst);
    }
    start(count).expect("registration");
    for _ in 0..50 {
        if mode().is_some() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    let s = status();
    println!(
        "power status: {s:?}; notified {} times",
        CALLS.load(Ordering::SeqCst)
    );
    assert!(
        s.mode.is_some(),
        "the registration reports the current mode at once"
    );
    stop();
    assert_eq!(mode(), None);
}

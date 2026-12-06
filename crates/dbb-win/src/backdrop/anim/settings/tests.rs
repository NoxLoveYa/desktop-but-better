use super::*;

fn settings(min_animate: Option<bool>, client_area: Option<bool>) -> AnimationSettings {
    AnimationSettings {
        min_animate,
        client_area,
    }
}

#[test]
fn animations_play_only_while_both_settings_are_on() {
    assert!(decide(settings(Some(true), Some(true))));
    assert!(!decide(settings(Some(false), Some(true))));
    assert!(!decide(settings(Some(true), Some(false))));
    assert!(!decide(settings(Some(false), Some(false))));
    // A setting that cannot be read is the Windows default: on.
    assert!(decide(settings(None, None)));
    assert!(decide(settings(Some(true), None)));
    assert!(!decide(settings(None, Some(false))));
}

#[test]
fn only_the_two_settings_make_a_read() {
    assert!(!is_animation_setting(0) && !is_animation_setting(0x0001));
    assert!(
        is_animation_setting(SPI_SETANIMATION) && is_animation_setting(SPI_SETCLIENTAREAANIMATION)
    );
    let before = reads();
    on_setting_change(SPI_SETANIMATION);
    assert!(reads() > before);
}

#[test]
fn every_kind_plays_by_default_and_each_can_be_switched_off() {
    let kinds = KindSwitches::default();
    for k in [
        Kind::Open,
        Kind::Hide,
        Kind::Close,
        Kind::Minimize,
        Kind::Restore,
        Kind::Maximize,
        Kind::RestoreDown,
    ] {
        assert!(kinds.allows(k), "{k:?}");
        assert!(KindSwitches::all().allows(k), "{k:?}");
        assert!(!kinds.with(k, false).allows(k), "{k:?}");
        assert!(!KindSwitches::none().allows(k), "{k:?}");
    }
    assert!(kinds.morphs() && !KindSwitches::none().morphs());
    assert!(KindSwitches::none().with(Kind::Maximize, true).morphs());
    assert!(!KindSwitches::none().allows(Kind::Open));
}

#[test]
fn the_master_switch_wins_over_the_kinds() {
    let off = AnimOptions {
        enabled: false,
        ..AnimOptions::default()
    };
    assert!(!off.active() && !off.plays(Kind::Open));
}

#[test]
fn the_lead_is_in_compositor_frames() {
    let options = AnimOptions {
        lead: Lead::Fixed { frames: 1.0 },
        ..AnimOptions::default()
    };
    assert_eq!(options.lead_100ns(1000.0 / 280.0, None), 35_714);
    assert!((frame_ms(144) - 6.944).abs() < 1e-3);
    // A display that reports no refresh rate (0, or 1 for "hardware default") is a 60 Hz one, not 1 Hz.
    for hz in [0, 1] {
        assert!((frame_ms(hz) - 1000.0 / 60.0).abs() < 1e-9, "{hz}");
    }
    assert!((frame_ms(2) - 500.0).abs() < 1e-9);
}

#[test]
fn the_product_lead_is_the_fixed_constant_and_ignores_an_estimate() {
    let options = AnimOptions::default();
    assert_eq!(
        options.lead,
        Lead::Fixed {
            frames: DEFAULT_LEAD_FRAMES
        }
    );
    assert_eq!(DEFAULT_LEAD_FRAMES, 1.5);
    let frame = 1000.0 / 240.0;
    let fixed = options.lead_100ns(frame, None);
    assert_eq!(fixed, 62_500);
    assert_eq!(options.lead_100ns(frame, Some(123_456)), fixed);
    // A refresh rate of 0 counts as 60 Hz through `frame_ms`: 1.5 frames of 16.7 ms.
    assert_eq!(options.lead_100ns(frame_ms(0), None), 250_000);
}

#[test]
fn a_measured_lead_is_the_seed_until_an_estimate_exists_and_then_the_estimate_plus_the_offset() {
    let options = AnimOptions {
        lead: Lead::Measured {
            offset_ms: -9.0,
            seed_frames: -1.0,
        },
        ..AnimOptions::default()
    };
    let frame = 4.0;
    assert_eq!(options.lead_100ns(frame, None), -40_000);
    // 12 ms estimated landing, minus 9 ms of offset.
    assert_eq!(options.lead_100ns(frame, Some(120_000)), 30_000);
    assert!(
        options.lead_100ns(frame_ms(0), None) < 0,
        "a zero refresh rate is the 60 Hz frame"
    );
}

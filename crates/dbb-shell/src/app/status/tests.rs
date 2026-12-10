use super::*;

fn keys(list: &[&str]) -> Vec<String> {
    list.iter().map(|k| k.to_string()).collect()
}

#[test]
fn each_setting_asks_for_its_own_item_only() {
    assert_eq!(
        Touched::of(&keys(&["top_bar.keyboard"])),
        Touched {
            keyboard_service: true,
            ..Touched::default()
        }
    );
    assert_eq!(
        Touched::of(&keys(&["top_bar.keyboard_label"])),
        Touched {
            keyboard_text: true,
            ..Touched::default()
        }
    );
    assert_eq!(
        Touched::of(&keys(&["top_bar.bluetooth"])),
        Touched {
            bluetooth: true,
            ..Touched::default()
        }
    );
    assert_eq!(
        Touched::of(&keys(&["top_bar.stats"])),
        Touched {
            stats_service: true,
            ..Touched::default()
        }
    );
}

#[test]
fn every_stats_value_style_and_interval_remakes_the_stats_view() {
    for key in [
        "top_bar.stats_cpu",
        "top_bar.stats_ram",
        "top_bar.stats_gpu",
        "top_bar.stats_gpu_temp",
        "top_bar.stats_net",
        "top_bar.stats_style",
        "top_bar.stats_interval",
    ] {
        assert_eq!(
            Touched::of(&keys(&[key])),
            Touched {
                stats_view: true,
                ..Touched::default()
            },
            "{key}"
        );
    }
}

#[test]
fn other_keys_touch_none_of_the_three_items() {
    // The plates are laid out by `settings_watch::plan`; the other items have their own keys.
    for key in [
        "top_bar.item_background.keyboard",
        "top_bar.item_background.bluetooth",
        "top_bar.item_background.stats",
        "top_bar.battery",
        "top_bar.network",
        "top_bar.display",
        "dock.icon_px",
        "clock.format",
    ] {
        assert_eq!(Touched::of(&keys(&[key])), Touched::default(), "{key}");
    }
    assert_eq!(Touched::of(&[]), Touched::default());
}

#[test]
fn a_batch_of_keys_adds_up() {
    let t = Touched::of(&keys(&[
        "top_bar.stats",
        "top_bar.stats_cpu",
        "top_bar.keyboard",
        "top_bar.bluetooth",
    ]));
    assert!(t.stats_service && t.stats_view && t.keyboard_service && t.bluetooth);
    assert!(!t.keyboard_text);
}

#[test]
fn the_bar_reads_the_values_its_settings_ask_for() {
    let top = TopBar {
        stats_cpu: true,
        stats_ram: false,
        stats_gpu: true,
        stats_gpu_temp: false,
        stats_net: true,
        ..TopBar::default()
    };
    let w = bar_values(&top);
    assert_eq!(
        (w.cpu, w.ram, w.gpu, w.gpu_temp, w.net),
        (true, false, true, false, true)
    );
    assert!(any_value(&w));
    assert!(!any_value(&Wanted::NONE));
}

/// The three workers follow their settings through `follow`, as `sync_*` does: a setting that is on starts its worker, off
/// stops it (`crate::stats` is the one whose thread is harmless to start in a test).
#[test]
fn the_stats_worker_runs_exactly_while_its_setting_is_on() {
    let _turn = stats::WORKER_TESTS
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let set = |on: bool| {
        follow(on, stats::start, stats::stop);
        dbb_win::stats::running()
    };
    assert!(set(true));
    assert!(set(true), "starting again changes nothing");
    assert!(!set(false));
    assert!(!set(false), "stopping again changes nothing");
    assert!(set(true));
    assert!(!set(false));
}

#[test]
fn the_state_starts_awake_unlocked_and_with_the_displays_on() {
    let s = StatusState::default();
    assert!(s.awake && s.unlocked && s.display_on);
    assert_eq!((s.keyboard_fg, s.keyboard_hkl), (0, None));
}

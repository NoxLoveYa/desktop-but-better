use super::*;
use crate::preset::tree::flatten;
use crate::{to_value, HoverEffect, Pin, Settings};

/// The keys of part 1 of the spec. A branch that has not got them yet lists them in `PRESET_KEYS` all the same.
const PART_1: [&str; 12] = [
    "glass.blur",
    "glass.refraction",
    "dock.corner_radius",
    "dock.indicator_style",
    "dock.indicator_color",
    "dock.magnify_spread",
    "dock.bounce",
    "clock.date_format",
    "motion.animations",
    "motion.speed",
    "accent.color",
    "accent.highlights",
];

fn leaf_keys(s: &Settings) -> Vec<String> {
    flatten(&to_value(s)).into_iter().map(|(k, _)| k).collect()
}

/// Settings with every list and per-monitor entry filled in, so a leaf cannot hide behind an empty value.
fn busy() -> Settings {
    let mut s = Settings::default();
    s.dock.pinned.push(Pin {
        path: Some("C:\\a.exe".into()),
        ..Pin::default()
    });
    s.launcher.pinned = Some(vec![Pin {
        path: Some("C:\\b.exe".into()),
        ..Pin::default()
    }]);
    s.dock.windows_pins.push("x".into());
    s.dock.unpinned.push("y".into());
    s.dock.hover_effect = HoverEffect::Lift;
    s.top_bar.tray_expanded.set("\\\\.\\DISPLAY1", true);
    s.motion.fps_ratio.set("\\\\.\\DISPLAY1", 0.75);
    s
}

#[test]
fn every_leaf_is_in_exactly_one_list() {
    for s in [Settings::default(), busy()] {
        for key in leaf_keys(&s) {
            let n = usize::from(PRESET_KEYS.contains(&key.as_str()))
                + usize::from(LOCAL_KEYS.contains(&key.as_str()));
            assert_eq!(
                n, 1,
                "{key} must be in exactly one of PRESET_KEYS and LOCAL_KEYS"
            );
        }
    }
}

#[test]
fn every_listed_key_exists_or_waits_for_part_1() {
    // `launcher.pinned` is a leaf only while the list exists, so the busy settings count too.
    let leaves = [leaf_keys(&Settings::default()), leaf_keys(&busy())].concat();
    for key in PRESET_KEYS.iter().chain(LOCAL_KEYS) {
        assert!(
            leaves.iter().any(|l| l == key) || PART_1.contains(key),
            "{key} is listed but the settings have no such key"
        );
    }
}

#[test]
fn lists_have_no_duplicates_and_do_not_overlap() {
    let mut all: Vec<&str> = PRESET_KEYS.iter().chain(LOCAL_KEYS).copied().collect();
    let n = all.len();
    all.sort_unstable();
    all.dedup();
    assert_eq!(all.len(), n);
}

#[test]
fn the_excluded_set_is_the_one_of_the_spec() {
    let mut local = LOCAL_KEYS.to_vec();
    local.sort_unstable();
    let mut spec = vec![
        "version",
        "glass.mode",
        "top_bar.enabled",
        "top_bar.tray",
        "top_bar.tray_expanded",
        // docs/audio-items.md 8: the kill switch, the endpoint ids, the shortcut and the ignore list stay on this PC.
        "top_bar.volume_switch",
        "top_bar.volume_hidden",
        "top_bar.microphone_hotkey",
        "top_bar.microphone_hidden",
        "top_bar.microphone_ignore",
        "motion.fps_ratio",
        "dock.enabled",
        "dock.monitor",
        "dock.pinned",
        "dock.pins_imported",
        "dock.windows_pins",
        "dock.unpinned",
        "monitors",
        "start_at_signin",
        // docs/window-switching.md: the switcher keys are never part of a shared preset.
        "switcher.enabled",
        "switcher.in_fullscreen",
        // docs/start-launcher.md 9: a preset never installs the launcher's keyboard hook or carries someone's pins.
        "launcher.enabled",
        "launcher.win_key",
        "launcher.file_search",
        "launcher.recent_files",
        "launcher.history",
        "launcher.windows",
        "launcher.commands",
        "launcher.web_engine",
        "launcher.pinned",
        // docs/window-switching.md 2.8: a preset never turns the administrator helper on.
        "apps.admin_windows",
        // docs/dock-extras.md 7.1: folder paths and corner bindings stay on this PC.
        "dock.stacks",
        "hot_corners.top_left",
        "hot_corners.top_right",
        "hot_corners.bottom_left",
        "hot_corners.bottom_right",
        "hot_corners.delay_ms",
    ];
    spec.sort_unstable();
    assert_eq!(local, spec);
}

#[test]
fn the_dock_extras_keys_are_split_as_the_spec_says() {
    // docs/dock-extras.md 7.1: four preset keys; the stacks (paths) and every hot corner key are local.
    for key in [
        "dock.jump_lists",
        "dock.jump_list_items",
        "dock.stack_items",
        "dock.recycle_bin",
    ] {
        assert!(is_preset_key(key) && !is_local_key(key), "{key}");
    }
    let leaves = leaf_keys(&busy());
    for key in leaves
        .iter()
        .filter(|k| k.starts_with("hot_corners.") || *k == "dock.stacks")
    {
        assert!(is_local_key(key) && !is_preset_key(key), "{key}");
    }
    assert_eq!(
        leaves
            .iter()
            .filter(|k| k.starts_with("hot_corners."))
            .count(),
        5
    );
    assert!(leaves.iter().any(|k| k == "dock.stacks"));
}

#[test]
fn the_part_1_keys_and_the_item_backgrounds_are_preset_keys() {
    for key in PART_1 {
        assert!(is_preset_key(key), "{key}");
    }
    for part in [
        "windows", "app", "clock", "tray", "display", "volume", "network", "battery", "bell",
    ] {
        assert!(is_preset_key(&format!("top_bar.item_background.{part}")));
    }
    assert!(is_local_key("dock.pinned") && !is_local_key("dock.icon_px"));
}

#[test]
fn the_keyboard_bluetooth_and_stats_keys_are_preset_keys() {
    let keys: Vec<String> = leaf_keys(&Settings::default())
        .into_iter()
        .filter(|k| {
            ["keyboard", "bluetooth", "stats"].iter().any(|item| {
                let top = format!("top_bar.{item}");
                let plate = format!("top_bar.item_background.{item}");
                *k == top || *k == plate || k.starts_with(&format!("{top}_"))
            })
        })
        .collect();
    assert_eq!(keys.len(), 14, "{keys:?}");
    for key in keys {
        assert!(is_preset_key(&key) && !is_local_key(&key), "{key}");
    }
}

#[test]
fn the_audio_items_are_in_presets_and_what_is_local_to_a_pc_is_not() {
    for key in [
        "top_bar.volume_apps",
        "top_bar.microphone",
        "top_bar.microphone_show",
        "top_bar.item_background.microphone",
    ] {
        assert!(is_preset_key(key) && !is_local_key(key), "{key}");
    }
    for key in [
        "top_bar.volume_switch",
        "top_bar.volume_hidden",
        "top_bar.microphone_hotkey",
        "top_bar.microphone_hidden",
        "top_bar.microphone_ignore",
    ] {
        assert!(is_local_key(key) && !is_preset_key(key), "{key}");
    }
}

#[test]
fn every_launcher_key_is_local_and_no_preset_key_is_a_launcher_key() {
    let launcher: Vec<String> = leaf_keys(&busy())
        .into_iter()
        .filter(|k| k.starts_with("launcher."))
        .collect();
    assert_eq!(launcher.len(), 9, "{launcher:?}");
    for key in &launcher {
        assert!(is_local_key(key) && !is_preset_key(key), "{key}");
    }
    assert!(!PRESET_KEYS.iter().any(|k| k.starts_with("launcher.")));
}

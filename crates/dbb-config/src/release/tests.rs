use super::*;
use crate::{
    AccentColor, CornerAction, DockMonitor, DockSpace, GlassMode, HotCorners, HoverEffect,
    IndicatorStyle, ItemBackground, KnownFolder, LabelStyle, LabelWeight, Monitors,
    MultiWindowClick, Scheme, Stack, WebEngine,
};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

/// A fresh folder under the system temp dir, removed on drop.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        static N: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "dbb-config-release-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn file(&self) -> PathBuf {
        self.0.join("desktop-but-better").join("settings.json")
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Every key of the bundled file, as the owner had them when the release defaults were taken (2026-12-06). Keys the
/// bundled file does not hold are the code defaults.
fn owner() -> Settings {
    let mut s = Settings::default();
    s.glass.mode = GlassMode::Refraction;
    s.glass.appearance = 1.0;
    s.glass.scheme = Scheme::Auto;
    s.glass.opacity = 1.0;
    s.glass.edge_dark = 1.0;
    s.glass.blur = 1.08;
    s.glass.refraction = 1.05;
    s.top_bar.enabled = true;
    s.top_bar.height_px = 37;
    s.top_bar.window_title = true;
    s.top_bar.notification_icon = false;
    s.top_bar.scale = 0.78;
    s.top_bar.background = true;
    s.top_bar.tray = true;
    s.top_bar.background_opacity = 100;
    s.top_bar.tray_expanded.default = true;
    s.top_bar.item_background = ItemBackground {
        clock: false,
        ..ItemBackground::default()
    };
    s.dock.enabled = true;
    s.dock.height_px = 71;
    s.dock.icon_px = 43;
    s.dock.gap_px = 8;
    s.dock.padding_px = 18;
    s.dock.bottom_gap_px = 6;
    s.dock.space = DockSpace::Autohide;
    s.dock.monitor = DockMonitor::All;
    s.dock.hover_effect = HoverEffect::Magnify;
    s.dock.magnification = 1.6;
    s.dock.label = true;
    s.dock.show_running = true;
    s.dock.scale = 0.75;
    s.dock.label_weight = LabelWeight::Bold;
    s.dock.label_px = 19;
    s.dock.label_style = LabelStyle::Plain;
    s.dock.label_offset_px = 9;
    s.dock.multi_window_click = MultiWindowClick::Recent;
    s.dock.hover_previews = true;
    s.dock.indicator_style = IndicatorStyle::Bar;
    s.dock.start_button = true;
    s.dock.corner_radius = 0.375;
    s.clock.format = "system".into();
    s.clock.seconds = false;
    s.clock.date_format = "ddd d MMM".into();
    // Owner decision, 2026-12-06: the switcher and its fullscreen keys are on for new users too.
    s.switcher.enabled = true;
    s.switcher.in_fullscreen = true;
    // Owner decision 1, 2026-12-08: a new install gets the launcher (and its Win key); the code defaults keep it off.
    s.launcher.enabled = true;
    s.monitors = Monitors::All;
    s.accent.color = AccentColor::System;
    s.accent.highlights = false;
    s
}

#[test]
fn the_bundled_file_parses_with_no_warnings_and_holds_the_owners_values() {
    let parsed = parse(RELEASE_DEFAULTS_JSON).unwrap();
    assert!(parsed.warnings.is_empty(), "{:?}", parsed.warnings);
    assert_eq!(parsed.settings, owner());
    assert_eq!(release_defaults(), owner());
}

#[test]
fn the_bundled_file_has_nothing_personal_or_machine_specific() {
    let Ok(Value::Object(root)) = serde_json::from_str::<Value>(RELEASE_DEFAULTS_JSON) else {
        panic!("the bundled file is not a JSON object");
    };
    for key in ["version", "ui", "start_at_signin"] {
        assert!(!root.contains_key(key), "{key}");
    }
    let dock = root["dock"].as_object().unwrap();
    for key in ["pinned", "windows_pins", "pins_imported", "unpinned"] {
        assert!(!dock.contains_key(key), "dock.{key}");
    }
    // The tray row's state is the default for every monitor, never one monitor's device name.
    let tray = root["top_bar"]["tray_expanded"].as_object().unwrap();
    assert_eq!(tray.keys().collect::<Vec<_>>(), ["*"]);
    // The frame-rate limit follows this PC's monitors: not in the release defaults.
    let limited = root
        .get("motion")
        .and_then(Value::as_object)
        .is_some_and(|m| m.contains_key("fps_ratio"));
    assert!(!limited, "motion.fps_ratio");
    let text = RELEASE_DEFAULTS_JSON.to_ascii_lowercase();
    for needle in ["users", "appdata", "c:\\", ".exe", "aumid", "\\\\"] {
        assert!(!text.contains(needle), "{needle}");
    }
}

#[test]
fn window_previews_on_hover_are_on_in_the_code_and_the_release_defaults() {
    assert!(Settings::default().dock.hover_previews);
    assert!(release_defaults().dock.hover_previews);
    assert!(RELEASE_DEFAULTS_JSON.contains("\"hover_previews\": true"));
}

#[test]
fn the_admin_helper_is_off_in_the_code_and_the_release_defaults() {
    // It installs an elevated program: only the user's own switch (one UAC prompt) turns it on, never a default.
    assert!(!Settings::default().apps.admin_windows);
    assert!(!release_defaults().apps.admin_windows);
    assert!(!RELEASE_DEFAULTS_JSON.contains("admin_windows"));
}

#[test]
fn the_media_volume_slider_is_on_in_the_code_and_the_release_defaults() {
    assert!(Settings::default().top_bar.media_volume);
    assert!(release_defaults().top_bar.media_volume);
    assert!(RELEASE_DEFAULTS_JSON.contains("\"media_volume\": true"));
}

#[test]
fn the_display_item_is_on_in_the_code_and_the_release_defaults_without_a_release_entry() {
    // docs/display-item.md 12 (owner decision D1): on for every install, so the release file needs no key for it.
    assert!(Settings::default().top_bar.display);
    assert!(release_defaults().top_bar.display);
    assert!(!release_defaults().top_bar.item_background.display);
    assert!(!RELEASE_DEFAULTS_JSON.contains("\"display\""));
}

#[test]
fn the_launcher_is_off_in_the_code_defaults_and_on_in_the_release_defaults() {
    let (code, release) = (Settings::default(), release_defaults());
    assert!(!code.launcher.enabled && release.launcher.enabled);
    assert!(release.launcher.win_key && release.launcher.file_search);
    assert!(release.launcher.recent_files && release.launcher.history);
    // The extras (`docs/launcher-extras.md` 6): on in both, DuckDuckGo in both.
    for l in [&code.launcher, &release.launcher] {
        assert!(l.windows && l.commands);
        assert_eq!(l.web_engine, WebEngine::DuckDuckGo);
    }
    assert!(RELEASE_DEFAULTS_JSON.contains("\"web_engine\": \"duckduckgo\""));
    // A file written before the launcher has no section and keeps Windows' Start.
    assert!(!parse("{}").unwrap().settings.launcher.enabled);
    assert!(
        parse(RELEASE_DEFAULTS_JSON)
            .unwrap()
            .settings
            .launcher
            .enabled
    );
    // The pins are the user's: the first panel open copies the dock's, so the bundled file holds none.
    assert_eq!(release.launcher.pinned, None);
    let Ok(Value::Object(root)) = serde_json::from_str::<Value>(RELEASE_DEFAULTS_JSON) else {
        panic!("the bundled file is not a JSON object");
    };
    assert!(!root["launcher"].as_object().unwrap().contains_key("pinned"));
}

#[test]
fn the_code_defaults_are_not_the_release_defaults() {
    // The code defaults stay what a key missing from a user's file takes.
    let (code, release) = (Settings::default(), release_defaults());
    assert!(!code.top_bar.tray && release.top_bar.tray);
    assert!(!code.dock.start_button && release.dock.start_button);
    assert_eq!(code.dock.pinned, release.dock.pinned);
}

#[test]
fn the_dock_extras_defaults_are_the_same_in_the_code_and_the_release_file() {
    // Owner decision D1 (2026-12-10): an upgraded install gets the Downloads stack and the bin, so the code defaults are
    // the release defaults. Every hot corner is off.
    let (code, release) = (Settings::default(), release_defaults());
    assert_eq!(code.dock.stacks, release.dock.stacks);
    assert_eq!(
        release.dock.stacks,
        [Stack::of_known(KnownFolder::Downloads)]
    );
    assert!(release.dock.recycle_bin && release.dock.jump_lists);
    assert_eq!(
        (release.dock.jump_list_items, release.dock.stack_items),
        (8, 20)
    );
    assert_eq!(release.hot_corners, HotCorners::default());
    assert_eq!(release.hot_corners.delay_ms, 300);
    assert!([
        release.hot_corners.top_left,
        release.hot_corners.top_right,
        release.hot_corners.bottom_left,
        release.hot_corners.bottom_right
    ]
    .iter()
    .all(|c| *c == CornerAction::None));
    assert_eq!(code.hot_corners, release.hot_corners);
}

#[test]
fn the_first_start_writes_the_bundled_defaults_with_the_version_and_returns_them() {
    let s = Scratch::new();
    let path = s.file();
    let first = load_or_seed(&path).unwrap();
    assert_eq!(first.settings, release_defaults());
    assert!(first.warnings.is_empty());
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(
        text.starts_with("{\n  \"version\": 1,\n  \"glass\""),
        "{text}"
    );
    let back = load(&path).unwrap();
    assert!(back.warnings.is_empty());
    assert_eq!(back.settings, release_defaults());
    // The folder holds the file and nothing else.
    assert_eq!(
        std::fs::read_dir(path.parent().unwrap()).unwrap().count(),
        1
    );
}

#[test]
fn seeding_happens_once_and_before_any_other_writer() {
    let s = Scratch::new();
    let path = s.file();
    assert!(seed_first_run(&path));
    assert!(!seed_first_run(&path), "the file exists now");
    // A user edit is never overwritten by a later start.
    atomic_write(&path, "{\"clock\": {\"seconds\": true}}\n").unwrap();
    assert!(!seed_first_run(&path));
    assert!(load_or_seed(&path).unwrap().settings.clock.seconds);
}

#[test]
fn an_existing_file_is_read_as_before_with_code_defaults_for_missing_keys() {
    let s = Scratch::new();
    let path = s.file();
    atomic_write(&path, "{\"dock\": {\"icon_px\": 60}}\n").unwrap();
    let p = load_or_seed(&path).unwrap();
    assert_eq!(p.settings.dock.icon_px, 60);
    assert_eq!(p.settings.dock.scale, Settings::default().dock.scale);
    assert!(!p.settings.top_bar.tray);
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "{\"dock\": {\"icon_px\": 60}}\n"
    );
}

#[test]
fn a_file_that_is_not_json_is_an_error_and_is_left_alone() {
    let s = Scratch::new();
    let path = s.file();
    atomic_write(&path, "{ not json").unwrap();
    assert!(load_or_seed(&path).is_err());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "{ not json");
}

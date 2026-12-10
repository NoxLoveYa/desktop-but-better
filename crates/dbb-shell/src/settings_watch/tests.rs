use super::*;
use dbb_config::{atomic_write, changed_keys, load};

fn keys(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| s.to_string()).collect()
}

#[test]
fn a_bar_switch_changes_the_bar_set_and_then_the_layout() {
    for k in [
        "top_bar.enabled",
        "dock.enabled",
        "dock.monitor",
        "monitors",
    ] {
        let a = plan(&keys(&[k]));
        assert!(a.bars && a.layout && !a.look, "{k}");
    }
}

#[test]
fn sizes_relayout_and_glass_keys_restyle() {
    for k in [
        "top_bar.scale",
        "dock.scale",
        "top_bar.height_px",
        "dock.height_px",
        "dock.icon_px",
        "dock.gap_px",
        "dock.padding_px",
        "dock.bottom_gap_px",
        "dock.space",
    ] {
        assert_eq!(
            plan(&keys(&[k])),
            Apply {
                layout: true,
                ..Apply::default()
            },
            "{k}"
        );
    }
    assert_eq!(
        plan(&keys(&["glass.scheme", "glass.opacity"])),
        Apply {
            look: true,
            ..Apply::default()
        }
    );
}

/// `glass.mode` is a `glass.*` key: switching it re-applies the look, and the app's look pass tells every bar whether
/// refraction is wanted (`App::sync_refraction`), so a toggle in the menu or the settings window takes effect live.
#[test]
fn switching_the_glass_mode_is_a_live_look_change() {
    assert_eq!(
        plan(&keys(&["glass.mode"])),
        Apply {
            look: true,
            ..Apply::default()
        }
    );
    // And it is a key of the file: an edit of `glass.mode` becomes exactly that key.
    let old = Settings::default();
    let mut new = old.clone();
    new.glass.mode = dbb_config::GlassMode::Refraction;
    assert_eq!(changed_keys(&old, &new), keys(&["glass.mode"]));
}

#[test]
fn the_top_bar_background_places_its_glass_and_both_keys_restyle() {
    assert_eq!(
        plan(&keys(&["top_bar.background"])),
        Apply {
            layout: true,
            look: true,
            ..Apply::default()
        }
    );
    assert_eq!(
        plan(&keys(&["top_bar.background_opacity"])),
        Apply {
            layout: true,
            look: true,
            ..Apply::default()
        }
    );
}

#[test]
fn each_element_background_is_a_live_layout_change_and_no_look_change() {
    for k in [
        "windows",
        "app",
        "clock",
        "tray",
        "display",
        "volume",
        "network",
        "battery",
        "bell",
        "keyboard",
        "bluetooth",
        "stats",
    ] {
        let key = format!("top_bar.item_background.{k}");
        assert_eq!(
            plan(&keys(&[key.as_str()])),
            Apply {
                layout: true,
                ..Apply::default()
            },
            "{key}"
        );
    }
}

#[test]
fn what_the_media_item_shows_is_a_live_layout_change_and_no_look_change() {
    for k in [
        "top_bar.media_artist",
        "top_bar.media_cover",
        "top_bar.media_volume",
        "top_bar.item_background.media",
        "top_bar.item_background.microphone",
    ] {
        assert_eq!(
            plan(&keys(&[k])),
            Apply {
                layout: true,
                ..Apply::default()
            },
            "{k}"
        );
    }
    // The item itself starts or stops the media service, which the app does by the key.
    assert!(!plan(&keys(&["top_bar.media"])).any());
}

#[test]
fn keys_nobody_reads_yet_and_an_empty_list_apply_nothing() {
    assert!(!plan(&keys(&["clock.format", "start_at_signin"])).any());
    assert!(!plan(&[]).any());
}

#[test]
fn the_dock_content_keys_relayout_the_dock() {
    for k in [
        "dock.pinned",
        "dock.hover_effect",
        "dock.magnification",
        "dock.label",
        "dock.show_running",
        "dock.start_button",
        "dock.label_weight",
        "dock.label_px",
        "dock.label_shadow",
        "dock.label_style",
        "dock.label_offset_px",
    ] {
        assert_eq!(
            plan(&keys(&[k])),
            Apply {
                layout: true,
                ..Apply::default()
            },
            "{k}"
        );
    }
}

/// The dock's look keys (docs/settings-presets.md 1.2): the corner radius, the indicator and the magnify spread are
/// sized or drawn by the layout pass.
#[test]
fn the_dock_look_keys_relayout_the_dock() {
    for k in [
        "dock.corner_radius",
        "dock.indicator_style",
        "dock.indicator_color",
        "dock.magnify_spread",
    ] {
        assert_eq!(
            plan(&keys(&[k])),
            Apply {
                layout: true,
                ..Apply::default()
            },
            "{k}"
        );
    }
}

/// `glass.blur` and `glass.refraction` are `glass.*` keys: the look is applied again, nothing is laid out.
#[test]
fn the_blur_and_the_refraction_restyle_and_lay_nothing_out() {
    for k in ["glass.blur", "glass.refraction"] {
        assert_eq!(
            plan(&keys(&[k])),
            Apply {
                look: true,
                ..Apply::default()
            },
            "{k}"
        );
    }
}

/// Later packages read these (`dock.bounce`: when an app starts; `motion.*`, `accent.*`: their own hooks), so the plan
/// does nothing for them.
#[test]
fn the_keys_of_other_packages_do_not_touch_the_plan() {
    assert!(!plan(&keys(&[
        "dock.bounce",
        "motion.animations",
        "motion.speed",
        "motion.fps_ratio",
        "accent.color",
        "accent.highlights",
    ]))
    .any());
}

/// The keys of P3b are reached through the hooks, and the hooks answer to nothing else.
#[test]
fn motion_accent_and_bounce_keys_run_their_hooks() {
    assert_eq!(hooks(&[]), Hooks::default());
    for k in ["motion.animations", "motion.speed", "motion.fps_ratio"] {
        assert_eq!(
            hooks(&keys(&[k])),
            Hooks {
                motion: true,
                ..Hooks::default()
            },
            "{k}"
        );
    }
    for k in ["accent.color", "accent.highlights"] {
        assert_eq!(
            hooks(&keys(&[k])),
            Hooks {
                accent: true,
                ..Hooks::default()
            },
            "{k}"
        );
    }
    assert_eq!(
        hooks(&keys(&["dock.bounce"])),
        Hooks {
            bounce: true,
            ..Hooks::default()
        }
    );
    for k in ["switcher.enabled", "switcher.in_fullscreen"] {
        assert_eq!(
            hooks(&keys(&[k])),
            Hooks {
                switcher: true,
                ..Hooks::default()
            },
            "{k}"
        );
    }
    // The admin helper: its key lays nothing out and runs only its own hook.
    assert!(!plan(&keys(&["apps.admin_windows"])).any());
    assert_eq!(
        hooks(&keys(&["apps.admin_windows"])),
        Hooks {
            admin_windows: true,
            ..Hooks::default()
        }
    );
    // The hover preview is a live state too: its key lays nothing out and runs only its own hook.
    assert!(!plan(&keys(&["dock.hover_previews"])).any());
    assert_eq!(
        hooks(&keys(&["dock.hover_previews"])),
        Hooks {
            hover_previews: true,
            ..Hooks::default()
        }
    );
    // The reveal zone only changes the height of the trigger's band: no layout, its own hook.
    assert!(!plan(&keys(&["dock.reveal_zone_px"])).any());
    assert_eq!(
        hooks(&keys(&["dock.reveal_zone_px"])),
        Hooks {
            reveal_zone: true,
            ..Hooks::default()
        }
    );
    // The launcher's keys (and the dock's pins its own copy follows) run its hook; `dock.pinned` also lays the dock out.
    for k in [
        "launcher.enabled",
        "launcher.win_key",
        "launcher.windows",
        "launcher.commands",
        "launcher.web_engine",
        "launcher.pinned",
        "dock.pinned",
    ] {
        assert_eq!(
            hooks(&keys(&[k])),
            Hooks {
                launcher: true,
                ..Hooks::default()
            },
            "{k}"
        );
    }
    assert!(!plan(&keys(&["launcher.history"])).any());
    // The keys of the other plans run no hook.
    assert_eq!(
        hooks(&keys(&[
            "dock.icon_px",
            "glass.blur",
            "clock.date_format",
            "dock.indicator_color"
        ])),
        Hooks::default()
    );
}

/// An edit of each P3b key becomes exactly that key, so the hooks are reached from a file. `clock.date_format` is a
/// `clock.` key: `apply_settings` hands every one of them to the top bars' `on_settings`.
#[test]
fn each_p3b_key_is_a_key_of_the_file() {
    use dbb_config::AccentColor;
    let old = Settings::default();
    type Edit = fn(&mut Settings);
    let edits: [(&str, Edit); 7] = [
        ("motion.animations", |s| s.motion.animations = false),
        ("motion.speed", |s| s.motion.speed = 2.0),
        ("motion.fps_ratio", |s| {
            s.motion.fps_ratio.set("\\\\.\\DISPLAY1", 0.75)
        }),
        ("accent.color", |s| s.accent.color = AccentColor::System),
        ("accent.highlights", |s| s.accent.highlights = true),
        ("clock.date_format", |s| s.clock.date_format = "none".into()),
        ("dock.bounce", |s| s.dock.bounce = false),
    ];
    for (key, edit) in edits {
        let mut new = old.clone();
        edit(&mut new);
        assert_eq!(changed_keys(&old, &new), keys(&[key]), "{key}");
    }
}

/// An edit of each key becomes exactly that key, so the plan above is reached from a file.
#[test]
fn each_dock_look_key_is_a_key_of_the_file() {
    use dbb_config::{IndicatorColor, IndicatorStyle};
    let old = Settings::default();
    type Edit = fn(&mut Settings);
    let edits: [(&str, Edit); 6] = [
        ("glass.blur", |s| s.glass.blur = 0.5),
        ("glass.refraction", |s| s.glass.refraction = 2.0),
        ("dock.corner_radius", |s| s.dock.corner_radius = 0.5),
        ("dock.indicator_style", |s| {
            s.dock.indicator_style = IndicatorStyle::Dot
        }),
        ("dock.indicator_color", |s| {
            s.dock.indicator_color = IndicatorColor::Accent
        }),
        ("dock.magnify_spread", |s| s.dock.magnify_spread = 3.0),
    ];
    for (key, edit) in edits {
        let mut new = old.clone();
        edit(&mut new);
        assert_eq!(changed_keys(&old, &new), keys(&[key]), "{key}");
    }
}

/// The round trip W4a-1 promised: a file edit becomes changed keys, and the keys become an `Apply`.
#[test]
fn a_settings_file_edit_becomes_an_apply() {
    let dir = std::env::temp_dir().join(format!("dbb-shell-settings-{}", std::process::id()));
    let path = dir.join("settings.json");
    atomic_write(
        &path,
        r#"{"dock": {"icon_px": 64}, "glass": {"scheme": "dark"}}"#,
    )
    .unwrap();
    let old = Settings::default();
    let new = load(&path).unwrap().settings;
    let a = plan(&changed_keys(&old, &new));
    assert_eq!(
        a,
        Apply {
            bars: false,
            layout: true,
            look: true
        }
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// The trailing group of the dock (stacks, Recycle Bin, items per stack) is laid out again when one of its keys changes.
#[test]
fn the_dock_extras_keys_lay_the_dock_out_again() {
    for k in ["dock.stacks", "dock.recycle_bin", "dock.stack_items"] {
        assert_eq!(
            plan(&keys(&[k])),
            Apply {
                layout: true,
                ..Apply::default()
            },
            "{k}"
        );
    }
}

/// The jump list options and the hot corners are live state: no layout, no look, only their hook.
#[test]
fn jump_and_corner_keys_run_their_hooks_only() {
    for k in ["dock.jump_lists", "dock.jump_list_items"] {
        assert_eq!(
            hooks(&keys(&[k])),
            Hooks {
                jump_options: true,
                ..Hooks::default()
            },
            "{k}"
        );
        assert!(!plan(&keys(&[k])).any(), "{k}");
    }
    for k in [
        "hot_corners.top_left",
        "hot_corners.top_right",
        "hot_corners.bottom_left",
        "hot_corners.bottom_right",
        "hot_corners.delay_ms",
    ] {
        assert_eq!(
            hooks(&keys(&[k])),
            Hooks {
                hot_corners: true,
                ..Hooks::default()
            },
            "{k}"
        );
        assert!(!plan(&keys(&[k])).any(), "{k}");
    }
}

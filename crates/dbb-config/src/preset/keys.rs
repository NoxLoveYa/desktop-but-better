//! Which settings keys a preset holds (`docs/settings-presets.md` 2.2). Two explicit lists: every leaf of the settings
//! must be in exactly one of them (a test walks `to_value(&Settings::default())`), so a new key fails the tests until its
//! package decides. A machine-specific key cannot slip in under a prefix.

/// Every key a preset holds, in table order. Includes the keys of part 1 of the spec; a key the settings do not have yet
/// is skipped by `capture`, `apply` and `diff` until it exists.
pub const PRESET_KEYS: &[&str] = &[
    "glass.appearance",
    "glass.blur",
    "glass.scheme",
    "glass.opacity",
    "glass.edge_dark",
    "glass.refraction",
    "top_bar.scale",
    "top_bar.height_px",
    "top_bar.window_title",
    "top_bar.notification_icon",
    "top_bar.display",
    "top_bar.volume",
    "top_bar.volume_apps",
    "top_bar.microphone",
    "top_bar.microphone_show",
    "top_bar.network",
    "top_bar.battery",
    "top_bar.keyboard",
    "top_bar.keyboard_label",
    "top_bar.bluetooth",
    "top_bar.stats",
    "top_bar.stats_cpu",
    "top_bar.stats_ram",
    "top_bar.stats_gpu",
    "top_bar.stats_gpu_temp",
    "top_bar.stats_net",
    "top_bar.stats_style",
    "top_bar.stats_interval",
    "top_bar.background",
    "top_bar.background_opacity",
    "top_bar.item_background.windows",
    "top_bar.item_background.app",
    "top_bar.item_background.clock",
    "top_bar.item_background.tray",
    "top_bar.item_background.display",
    "top_bar.item_background.volume",
    "top_bar.item_background.network",
    "top_bar.item_background.battery",
    "top_bar.item_background.bell",
    "top_bar.item_background.media",
    "top_bar.item_background.keyboard",
    "top_bar.item_background.bluetooth",
    "top_bar.item_background.stats",
    "top_bar.item_background.microphone",
    "top_bar.media",
    "top_bar.media_artist",
    "top_bar.media_cover",
    "top_bar.media_volume",
    "dock.scale",
    "dock.height_px",
    "dock.icon_px",
    "dock.gap_px",
    "dock.padding_px",
    "dock.bottom_gap_px",
    "dock.corner_radius",
    "dock.space",
    "dock.reveal_zone_px",
    "dock.hover_effect",
    "dock.magnification",
    "dock.magnify_spread",
    "dock.label",
    "dock.label_weight",
    "dock.label_px",
    "dock.label_shadow",
    "dock.label_style",
    "dock.label_offset_px",
    "dock.show_running",
    "dock.start_button",
    "dock.bounce",
    "dock.indicator_style",
    "dock.indicator_color",
    "dock.multi_window_click",
    "dock.hover_previews",
    "dock.jump_lists",
    "dock.jump_list_items",
    "dock.stack_items",
    "dock.recycle_bin",
    "clock.format",
    "clock.date_format",
    "clock.seconds",
    "motion.animations",
    "motion.speed",
    "accent.color",
    "accent.highlights",
];

/// Every key of the file that a preset never holds: this PC's setup, records of this PC, and what could hide the bar or
/// name a program.
pub const LOCAL_KEYS: &[&str] = &[
    "version",
    "glass.mode",
    "top_bar.enabled",
    "top_bar.tray",
    "top_bar.tray_expanded",
    // Audio (`docs/audio-items.md` 8): the switch is a kill switch for an undocumented API, the ids are per PC, the
    // shortcut depends on the keyboard, and the ignore list names programs.
    "top_bar.volume_switch",
    "top_bar.volume_hidden",
    "top_bar.microphone_hotkey",
    "top_bar.microphone_hidden",
    "top_bar.microphone_ignore",
    // The frame-rate limit follows this PC's monitors (device names, refresh rates).
    "motion.fps_ratio",
    "dock.enabled",
    "dock.monitor",
    "dock.pinned",
    "dock.pins_imported",
    "dock.windows_pins",
    "dock.unpinned",
    "monitors",
    "start_at_signin",
    // A pasted preset must never install a keyboard hook (`docs/window-switching.md`).
    "switcher.enabled",
    "switcher.in_fullscreen",
    // A pasted preset must never install a keyboard hook or carry someone's pins (`docs/start-launcher.md` 9).
    "launcher.enabled",
    "launcher.win_key",
    "launcher.file_search",
    "launcher.recent_files",
    "launcher.history",
    "launcher.windows",
    "launcher.commands",
    "launcher.web_engine",
    "launcher.pinned",
    // A pasted preset must never ask for an administrator helper (`docs/window-switching.md` 2.8).
    "apps.admin_windows",
    // Folder paths of this PC (`docs/dock-extras.md` 7.1), and input bindings like `switcher.*`: a pasted preset must never
    // bind a corner to an action.
    "dock.stacks",
    "hot_corners.top_left",
    "hot_corners.top_right",
    "hot_corners.bottom_left",
    "hot_corners.bottom_right",
    "hot_corners.delay_ms",
];

/// Whether `key` is a preset key.
pub fn is_preset_key(key: &str) -> bool {
    PRESET_KEYS.contains(&key)
}

/// Whether `key` is a known key that presets leave alone.
pub fn is_local_key(key: &str) -> bool {
    LOCAL_KEYS.contains(&key)
}

#[cfg(test)]
mod tests;

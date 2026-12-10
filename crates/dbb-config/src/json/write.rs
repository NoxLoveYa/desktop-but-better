//! The settings as JSON: the nested object, the pretty text and the one-bool-or-object tray form.

use serde_json::{json, Value};

use super::{Obj, ALL_MONITORS};
use crate::{Choice, FpsRatio, Pin, Settings, Stack, TrayExpanded, FILE_VERSION};

/// Five decimals, so the file shows `0.25`, not `0.25000000298`, and a value does not drift on a round trip.
fn float(v: f32) -> Value {
    let rounded = (f64::from(v) * 1e5).round() / 1e5;
    serde_json::Number::from_f64(rounded).map_or(Value::Null, Value::Number)
}

fn pin_value(p: &Pin) -> Value {
    let mut m = Obj::new();
    for (k, v) in [
        ("aumid", &p.aumid),
        ("path", &p.path),
        ("args", &p.args),
        ("name", &p.name),
    ] {
        if let Some(s) = v {
            m.insert(k.into(), Value::String(s.clone()));
        }
    }
    Value::Object(m)
}

/// `top_bar.tray_expanded` as the file shows it: one bool while no monitor has an entry of its own (the form that older
/// versions read and write), else an object.
fn tray_expanded_value(t: &TrayExpanded) -> Value {
    if t.monitors.is_empty() {
        return Value::Bool(t.default);
    }
    let mut m = Obj::new();
    if t.default {
        m.insert(ALL_MONITORS.into(), Value::Bool(true));
    }
    for (device, on) in &t.monitors {
        m.insert(device.clone(), Value::Bool(*on));
    }
    Value::Object(m)
}

/// `motion.fps_ratio` as the file shows it: an object, `"*"` first and only when it differs from the code's default (a
/// star that repeated today's default would freeze it in the file, and a later change of the default would not reach it).
fn fps_ratio_value(f: &FpsRatio) -> Value {
    let mut m = Obj::new();
    if f.default != FpsRatio::default().default {
        m.insert(ALL_MONITORS.into(), float(f.default));
    }
    for (device, ratio) in &f.monitors {
        m.insert(device.clone(), float(*ratio));
    }
    Value::Object(m)
}

/// The `glass` section of the settings object.
fn glass_value(s: &Settings) -> Value {
    json!({
        "mode": s.glass.mode.name(),
        "appearance": float(s.glass.appearance),
        "scheme": s.glass.scheme.name(),
        "opacity": float(s.glass.opacity),
        "edge_dark": float(s.glass.edge_dark),
        "blur": float(s.glass.blur),
        "refraction": float(s.glass.refraction),
    })
}

/// The `top_bar` section of the settings object.
fn top_bar_value(s: &Settings) -> Value {
    json!({
        "enabled": s.top_bar.enabled,
        "scale": float(s.top_bar.scale),
        "height_px": s.top_bar.height_px,
        "window_title": s.top_bar.window_title,
        "notification_icon": s.top_bar.notification_icon,
        "media": s.top_bar.media,
        "media_artist": s.top_bar.media_artist,
        "media_cover": s.top_bar.media_cover,
        "media_volume": s.top_bar.media_volume,
        "display": s.top_bar.display,
        "volume": s.top_bar.volume,
        "volume_apps": s.top_bar.volume_apps,
        "volume_switch": s.top_bar.volume_switch,
        "volume_hidden": s.top_bar.volume_hidden,
        "microphone": s.top_bar.microphone,
        "microphone_show": s.top_bar.microphone_show.name(),
        "microphone_hotkey": s.top_bar.microphone_hotkey,
        "microphone_hidden": s.top_bar.microphone_hidden,
        "microphone_ignore": s.top_bar.microphone_ignore,
        "network": s.top_bar.network,
        "battery": s.top_bar.battery,
        "keyboard": s.top_bar.keyboard,
        "keyboard_label": s.top_bar.keyboard_label.name(),
        "bluetooth": s.top_bar.bluetooth,
        "stats": s.top_bar.stats,
        "stats_cpu": s.top_bar.stats_cpu,
        "stats_ram": s.top_bar.stats_ram,
        "stats_gpu": s.top_bar.stats_gpu,
        "stats_gpu_temp": s.top_bar.stats_gpu_temp,
        "stats_net": s.top_bar.stats_net,
        "stats_style": s.top_bar.stats_style.name(),
        "stats_interval": s.top_bar.stats_interval,
        "tray": s.top_bar.tray,
        "tray_expanded": tray_expanded_value(&s.top_bar.tray_expanded),
        "background": s.top_bar.background,
        "background_opacity": s.top_bar.background_opacity,
        "item_background": {
            "windows": s.top_bar.item_background.windows,
            "app": s.top_bar.item_background.app,
            "clock": s.top_bar.item_background.clock,
            "tray": s.top_bar.item_background.tray,
            "display": s.top_bar.item_background.display,
            "volume": s.top_bar.item_background.volume,
            "network": s.top_bar.item_background.network,
            "battery": s.top_bar.item_background.battery,
            "bell": s.top_bar.item_background.bell,
            "media": s.top_bar.item_background.media,
            "keyboard": s.top_bar.item_background.keyboard,
            "bluetooth": s.top_bar.item_background.bluetooth,
            "stats": s.top_bar.item_background.stats,
            "microphone": s.top_bar.item_background.microphone,
        },
    })
}

/// The `dock` section of the settings object.
fn dock_value(s: &Settings) -> Value {
    json!({
        "enabled": s.dock.enabled,
        "scale": float(s.dock.scale),
        "height_px": s.dock.height_px,
        "icon_px": s.dock.icon_px,
        "gap_px": s.dock.gap_px,
        "padding_px": s.dock.padding_px,
        "bottom_gap_px": s.dock.bottom_gap_px,
        "reveal_zone_px": s.dock.reveal_zone_px,
        "corner_radius": float(s.dock.corner_radius),
        "space": s.dock.space.name(),
        "monitor": s.dock.monitor.name(),
        "hover_effect": s.dock.hover_effect.name(),
        "magnification": float(s.dock.magnification),
        "magnify_spread": float(s.dock.magnify_spread),
        "bounce": s.dock.bounce,
        "indicator_style": s.dock.indicator_style.name(),
        "indicator_color": s.dock.indicator_color.name(),
        "multi_window_click": s.dock.multi_window_click.name(),
        "hover_previews": s.dock.hover_previews,
        "label": s.dock.label,
        "label_weight": s.dock.label_weight.name(),
        "label_px": s.dock.label_px,
        "label_shadow": s.dock.label_shadow,
        "label_style": s.dock.label_style.name(),
        "label_offset_px": s.dock.label_offset_px,
        "show_running": s.dock.show_running,
        "start_button": s.dock.start_button,
        "pinned": s.dock.pinned.iter().map(pin_value).collect::<Vec<_>>(),
        "pins_imported": s.dock.pins_imported,
        "windows_pins": s.dock.windows_pins,
        "unpinned": s.dock.unpinned,
        "jump_lists": s.dock.jump_lists,
        "jump_list_items": s.dock.jump_list_items,
        "stacks": s.dock.stacks.iter().map(Stack::to_value).collect::<Vec<_>>(),
        "stack_items": s.dock.stack_items,
        "recycle_bin": s.dock.recycle_bin,
    })
}

/// The `launcher` section of the settings object. `pinned` is there only when the list is: absent and empty differ.
fn launcher_value(s: &Settings) -> Value {
    let l = &s.launcher;
    let mut m = Obj::new();
    m.insert("enabled".into(), Value::Bool(l.enabled));
    m.insert("win_key".into(), Value::Bool(l.win_key));
    m.insert("file_search".into(), Value::Bool(l.file_search));
    m.insert("recent_files".into(), Value::Bool(l.recent_files));
    m.insert("history".into(), Value::Bool(l.history));
    m.insert("windows".into(), Value::Bool(l.windows));
    m.insert("commands".into(), Value::Bool(l.commands));
    m.insert(
        "web_engine".into(),
        Value::String(l.web_engine.name().into()),
    );
    if let Some(pins) = &l.pinned {
        m.insert(
            "pinned".into(),
            Value::Array(pins.iter().map(pin_value).collect()),
        );
    }
    Value::Object(m)
}

/// The whole settings as a nested JSON object, every key present (but `launcher.pinned` while it is absent), in table
/// order.
pub fn to_value(s: &Settings) -> Value {
    json!({
        "version": FILE_VERSION,
        "glass": glass_value(s),
        "top_bar": top_bar_value(s),
        "dock": dock_value(s),
        "clock": {
            "format": s.clock.format,
            "seconds": s.clock.seconds,
            "date_format": s.clock.date_format,
        },
        "motion": {
            "animations": s.motion.animations,
            "speed": float(s.motion.speed),
            "fps_ratio": fps_ratio_value(&s.motion.fps_ratio),
        },
        "accent": {
            "color": s.accent.color.to_text(),
            "highlights": s.accent.highlights,
        },
        "switcher": {
            "enabled": s.switcher.enabled,
            "in_fullscreen": s.switcher.in_fullscreen,
        },
        "launcher": launcher_value(s),
        "apps": {
            "admin_windows": s.apps.admin_windows,
        },
        "hot_corners": {
            "top_left": s.hot_corners.top_left.name(),
            "top_right": s.hot_corners.top_right.name(),
            "bottom_left": s.hot_corners.bottom_left.name(),
            "bottom_right": s.hot_corners.bottom_right.name(),
            "delay_ms": s.hot_corners.delay_ms,
        },
        "monitors": s.monitors.name(),
        "start_at_signin": s.start_at_signin,
    })
}

/// `to_value` as pretty text with a final newline.
pub fn to_json(s: &Settings) -> String {
    let mut text = serde_json::to_string_pretty(&to_value(s)).unwrap_or_default();
    text.push('\n');
    text
}

//! Reading and writing one key of the settings by its dotted name, one function per section. A section function returns
//! `None` for a key that is not its own, so `get` and `set` try the sections in turn.

use dbb_config::{
    check_date_format, hotkey, AccentColor, CornerAction, DockMonitor, DockSpace, FpsRatio,
    GlassMode, HoverEffect, IndicatorColor, IndicatorStyle, KeyboardLabel, LabelStyle, LabelWeight,
    MicShow, Monitors, MultiWindowClick, Scheme, Settings, StatsStyle, WebEngine,
};

use super::{choice, name, num_of, Value};

fn num(n: f32) -> Value {
    Value::Num(f64::from(n))
}

/// `r` with every ratio clamped to its range, and the entries that repeat the default dropped (as the file reads it).
fn clamped_ratios(r: &FpsRatio) -> FpsRatio {
    let mut out = FpsRatio {
        default: dbb_config::clamp_ratio(f64::from(r.default)) as f32,
        ..FpsRatio::default()
    };
    for (device, ratio) in &r.monitors {
        out.set(device, *ratio);
    }
    out
}

/// The value of a key in `s`; `None` for a key this window does not know.
pub fn get(s: &Settings, key: &str) -> Option<Value> {
    get_root(s, key)
        .or_else(|| get_glass(s, key))
        .or_else(|| get_top_bar(s, key))
        .or_else(|| get_clock(s, key))
        .or_else(|| get_dock(s, key))
        .or_else(|| get_look(s, key))
        .or_else(|| get_hot_corners(s, key))
}

fn get_root(s: &Settings, key: &str) -> Option<Value> {
    Some(match key {
        "start_at_signin" => Value::Bool(s.start_at_signin),
        "monitors" => name(s.monitors),
        _ => return None,
    })
}

fn get_glass(s: &Settings, key: &str) -> Option<Value> {
    Some(match key {
        "glass.mode" => name(s.glass.mode),
        "glass.scheme" => name(s.glass.scheme),
        "glass.appearance" => num(s.glass.appearance),
        "glass.opacity" => num(s.glass.opacity),
        "glass.edge_dark" => num(s.glass.edge_dark),
        "glass.blur" => num(s.glass.blur),
        "glass.refraction" => num(s.glass.refraction),
        _ => return None,
    })
}

fn get_top_bar(s: &Settings, key: &str) -> Option<Value> {
    let t = &s.top_bar;
    let i = &t.item_background;
    Some(match key {
        "top_bar.enabled" => Value::Bool(t.enabled),
        "top_bar.scale" => num(t.scale),
        "top_bar.height_px" => Value::Num(f64::from(t.height_px)),
        "top_bar.window_title" => Value::Bool(t.window_title),
        "top_bar.notification_icon" => Value::Bool(t.notification_icon),
        "top_bar.media" => Value::Bool(t.media),
        "top_bar.media_artist" => Value::Bool(t.media_artist),
        "top_bar.media_cover" => Value::Bool(t.media_cover),
        "top_bar.media_volume" => Value::Bool(t.media_volume),
        "top_bar.display" => Value::Bool(t.display),
        "top_bar.volume" => Value::Bool(t.volume),
        "top_bar.volume_apps" => Value::Bool(t.volume_apps),
        "top_bar.volume_switch" => Value::Bool(t.volume_switch),
        "top_bar.microphone" => Value::Bool(t.microphone),
        "top_bar.microphone_show" => name(t.microphone_show),
        "top_bar.microphone_hotkey" => Value::Name(t.microphone_hotkey.clone()),
        "top_bar.network" => Value::Bool(t.network),
        "top_bar.battery" => Value::Bool(t.battery),
        "top_bar.keyboard" => Value::Bool(t.keyboard),
        "top_bar.keyboard_label" => name(t.keyboard_label),
        "top_bar.bluetooth" => Value::Bool(t.bluetooth),
        "top_bar.stats" => Value::Bool(t.stats),
        "top_bar.stats_cpu" => Value::Bool(t.stats_cpu),
        "top_bar.stats_ram" => Value::Bool(t.stats_ram),
        "top_bar.stats_gpu" => Value::Bool(t.stats_gpu),
        "top_bar.stats_gpu_temp" => Value::Bool(t.stats_gpu_temp),
        "top_bar.stats_net" => Value::Bool(t.stats_net),
        "top_bar.stats_style" => name(t.stats_style),
        "top_bar.stats_interval" => Value::Num(f64::from(t.stats_interval)),
        "top_bar.tray" => Value::Bool(t.tray),
        "top_bar.background" => Value::Bool(t.background),
        "top_bar.background_opacity" => Value::Num(f64::from(t.background_opacity)),
        "top_bar.item_background.windows" => Value::Bool(i.windows),
        "top_bar.item_background.app" => Value::Bool(i.app),
        "top_bar.item_background.clock" => Value::Bool(i.clock),
        "top_bar.item_background.tray" => Value::Bool(i.tray),
        "top_bar.item_background.display" => Value::Bool(i.display),
        "top_bar.item_background.volume" => Value::Bool(i.volume),
        "top_bar.item_background.network" => Value::Bool(i.network),
        "top_bar.item_background.battery" => Value::Bool(i.battery),
        "top_bar.item_background.bell" => Value::Bool(i.bell),
        "top_bar.item_background.media" => Value::Bool(i.media),
        "top_bar.item_background.keyboard" => Value::Bool(i.keyboard),
        "top_bar.item_background.bluetooth" => Value::Bool(i.bluetooth),
        "top_bar.item_background.stats" => Value::Bool(i.stats),
        "top_bar.item_background.microphone" => Value::Bool(i.microphone),
        _ => return None,
    })
}

fn get_clock(s: &Settings, key: &str) -> Option<Value> {
    Some(match key {
        "clock.format" => Value::Name(s.clock.format.clone()),
        "clock.seconds" => Value::Bool(s.clock.seconds),
        "clock.date_format" => Value::Name(s.clock.date_format.clone()),
        _ => return None,
    })
}

fn get_dock(s: &Settings, key: &str) -> Option<Value> {
    let d = &s.dock;
    Some(match key {
        "dock.scale" => num(d.scale),
        "dock.enabled" => Value::Bool(d.enabled),
        "dock.height_px" => Value::Num(f64::from(d.height_px)),
        "dock.icon_px" => Value::Num(f64::from(d.icon_px)),
        "dock.gap_px" => Value::Num(f64::from(d.gap_px)),
        "dock.padding_px" => Value::Num(f64::from(d.padding_px)),
        "dock.bottom_gap_px" => Value::Num(f64::from(d.bottom_gap_px)),
        "dock.reveal_zone_px" => Value::Num(f64::from(d.reveal_zone_px)),
        "dock.corner_radius" => num(d.corner_radius),
        "dock.space" => name(d.space),
        "dock.monitor" => name(d.monitor),
        "dock.hover_effect" => name(d.hover_effect),
        "dock.magnification" => num(d.magnification),
        "dock.magnify_spread" => num(d.magnify_spread),
        "dock.bounce" => Value::Bool(d.bounce),
        "dock.indicator_style" => name(d.indicator_style),
        "dock.indicator_color" => name(d.indicator_color),
        "dock.multi_window_click" => name(d.multi_window_click),
        "dock.hover_previews" => Value::Bool(d.hover_previews),
        "dock.label" => Value::Bool(d.label),
        "dock.label_weight" => name(d.label_weight),
        "dock.label_px" => Value::Num(f64::from(d.label_px)),
        "dock.label_shadow" => Value::Bool(d.label_shadow),
        "dock.label_style" => name(d.label_style),
        "dock.label_offset_px" => Value::Num(f64::from(d.label_offset_px)),
        "dock.show_running" => Value::Bool(d.show_running),
        "dock.start_button" => Value::Bool(d.start_button),
        "dock.pinned" => Value::Pins(d.pinned.clone()),
        "dock.jump_lists" => Value::Bool(d.jump_lists),
        "dock.jump_list_items" => Value::Num(f64::from(d.jump_list_items)),
        "dock.stack_items" => Value::Num(f64::from(d.stack_items)),
        "dock.recycle_bin" => Value::Bool(d.recycle_bin),
        _ => return None,
    })
}

/// `hot_corners.*`.
fn get_hot_corners(s: &Settings, key: &str) -> Option<Value> {
    let h = &s.hot_corners;
    Some(match key {
        "hot_corners.top_left" => name(h.top_left),
        "hot_corners.top_right" => name(h.top_right),
        "hot_corners.bottom_left" => name(h.bottom_left),
        "hot_corners.bottom_right" => name(h.bottom_right),
        "hot_corners.delay_ms" => Value::Num(f64::from(h.delay_ms)),
        _ => return None,
    })
}

/// `motion.*`, `accent.*`, `switcher.*`, `launcher.*` and `apps.*`. `launcher.pinned` has no row.
fn get_look(s: &Settings, key: &str) -> Option<Value> {
    Some(match key {
        "motion.animations" => Value::Bool(s.motion.animations),
        "motion.speed" => num(s.motion.speed),
        "motion.fps_ratio" => Value::Ratios(s.motion.fps_ratio.clone()),
        "accent.color" => Value::Name(s.accent.color.to_text()),
        "accent.highlights" => Value::Bool(s.accent.highlights),
        "switcher.enabled" => Value::Bool(s.switcher.enabled),
        "switcher.in_fullscreen" => Value::Bool(s.switcher.in_fullscreen),
        "launcher.enabled" => Value::Bool(s.launcher.enabled),
        "launcher.win_key" => Value::Bool(s.launcher.win_key),
        "launcher.file_search" => Value::Bool(s.launcher.file_search),
        "launcher.recent_files" => Value::Bool(s.launcher.recent_files),
        "launcher.history" => Value::Bool(s.launcher.history),
        "launcher.windows" => Value::Bool(s.launcher.windows),
        "launcher.commands" => Value::Bool(s.launcher.commands),
        "launcher.web_engine" => name(s.launcher.web_engine),
        "apps.admin_windows" => Value::Bool(s.apps.admin_windows),
        _ => return None,
    })
}

fn flag(v: &Value) -> Option<bool> {
    match v {
        Value::Bool(b) => Some(*b),
        _ => None,
    }
}

/// The answer of a section function for a key it owns: whether the value was accepted.
fn done<T>(accepted: Option<T>) -> Option<bool> {
    Some(accepted.is_some())
}

/// Stores `v` under `key` in `s`. A number is clamped to its range first. Returns false, and changes nothing, for an
/// unknown key, a value of the wrong kind, an unknown choice name, an empty clock format, a bad date format or a bad
/// accent colour.
pub fn set(s: &mut Settings, key: &str, v: &Value) -> bool {
    set_root(s, key, v)
        .or_else(|| set_glass(s, key, v))
        .or_else(|| set_top_bar(s, key, v))
        .or_else(|| set_clock(s, key, v))
        .or_else(|| set_dock(s, key, v))
        .or_else(|| set_look(s, key, v))
        .or_else(|| set_hot_corners(s, key, v))
        .unwrap_or(false)
}

fn set_root(s: &mut Settings, key: &str, v: &Value) -> Option<bool> {
    match key {
        "start_at_signin" => done(flag(v).map(|b| s.start_at_signin = b)),
        "monitors" => done(choice::<Monitors>(v).map(|c| s.monitors = c)),
        _ => None,
    }
}

fn set_glass(s: &mut Settings, key: &str, v: &Value) -> Option<bool> {
    let g = &mut s.glass;
    match key {
        "glass.mode" => done(choice::<GlassMode>(v).map(|c| g.mode = c)),
        "glass.scheme" => done(choice::<Scheme>(v).map(|c| g.scheme = c)),
        "glass.appearance" => done(num_of(key, v).map(|n| g.appearance = n as f32)),
        "glass.opacity" => done(num_of(key, v).map(|n| g.opacity = n as f32)),
        "glass.edge_dark" => done(num_of(key, v).map(|n| g.edge_dark = n as f32)),
        "glass.blur" => done(num_of(key, v).map(|n| g.blur = n as f32)),
        "glass.refraction" => done(num_of(key, v).map(|n| g.refraction = n as f32)),
        _ => None,
    }
}

fn set_top_bar(s: &mut Settings, key: &str, v: &Value) -> Option<bool> {
    let t = &mut s.top_bar;
    match key {
        "top_bar.enabled" => done(flag(v).map(|b| t.enabled = b)),
        "top_bar.scale" => done(num_of(key, v).map(|n| t.scale = n as f32)),
        "top_bar.height_px" => done(num_of(key, v).map(|n| t.height_px = n as u32)),
        "top_bar.window_title" => done(flag(v).map(|b| t.window_title = b)),
        "top_bar.notification_icon" => done(flag(v).map(|b| t.notification_icon = b)),
        "top_bar.media" => done(flag(v).map(|b| t.media = b)),
        "top_bar.media_artist" => done(flag(v).map(|b| t.media_artist = b)),
        "top_bar.media_cover" => done(flag(v).map(|b| t.media_cover = b)),
        "top_bar.media_volume" => done(flag(v).map(|b| t.media_volume = b)),
        "top_bar.display" => done(flag(v).map(|b| t.display = b)),
        "top_bar.volume" => done(flag(v).map(|b| t.volume = b)),
        "top_bar.volume_apps" => done(flag(v).map(|b| t.volume_apps = b)),
        "top_bar.volume_switch" => done(flag(v).map(|b| t.volume_switch = b)),
        "top_bar.microphone" => done(flag(v).map(|b| t.microphone = b)),
        "top_bar.microphone_show" => done(choice::<MicShow>(v).map(|c| t.microphone_show = c)),
        "top_bar.microphone_hotkey" => done(match v {
            Value::Name(n) if hotkey::is_valid(n) => {
                t.microphone_hotkey = n.trim().to_string();
                Some(())
            }
            _ => None,
        }),
        "top_bar.network" => done(flag(v).map(|b| t.network = b)),
        "top_bar.battery" => done(flag(v).map(|b| t.battery = b)),
        "top_bar.keyboard" => done(flag(v).map(|b| t.keyboard = b)),
        "top_bar.keyboard_label" => done(choice::<KeyboardLabel>(v).map(|c| t.keyboard_label = c)),
        "top_bar.bluetooth" => done(flag(v).map(|b| t.bluetooth = b)),
        "top_bar.stats" => done(flag(v).map(|b| t.stats = b)),
        "top_bar.stats_cpu" => done(flag(v).map(|b| t.stats_cpu = b)),
        "top_bar.stats_ram" => done(flag(v).map(|b| t.stats_ram = b)),
        "top_bar.stats_gpu" => done(flag(v).map(|b| t.stats_gpu = b)),
        "top_bar.stats_gpu_temp" => done(flag(v).map(|b| t.stats_gpu_temp = b)),
        "top_bar.stats_net" => done(flag(v).map(|b| t.stats_net = b)),
        "top_bar.stats_style" => done(choice::<StatsStyle>(v).map(|c| t.stats_style = c)),
        "top_bar.stats_interval" => done(num_of(key, v).map(|n| t.stats_interval = n as u32)),
        "top_bar.tray" => done(flag(v).map(|b| t.tray = b)),
        "top_bar.background" => done(flag(v).map(|b| t.background = b)),
        "top_bar.background_opacity" => {
            done(num_of(key, v).map(|n| t.background_opacity = n as u32))
        }
        _ => set_item_background(&mut t.item_background, key, v),
    }
}

fn set_item_background(i: &mut dbb_config::ItemBackground, key: &str, v: &Value) -> Option<bool> {
    match key {
        "top_bar.item_background.windows" => done(flag(v).map(|b| i.windows = b)),
        "top_bar.item_background.app" => done(flag(v).map(|b| i.app = b)),
        "top_bar.item_background.clock" => done(flag(v).map(|b| i.clock = b)),
        "top_bar.item_background.tray" => done(flag(v).map(|b| i.tray = b)),
        "top_bar.item_background.display" => done(flag(v).map(|b| i.display = b)),
        "top_bar.item_background.volume" => done(flag(v).map(|b| i.volume = b)),
        "top_bar.item_background.network" => done(flag(v).map(|b| i.network = b)),
        "top_bar.item_background.battery" => done(flag(v).map(|b| i.battery = b)),
        "top_bar.item_background.bell" => done(flag(v).map(|b| i.bell = b)),
        "top_bar.item_background.media" => done(flag(v).map(|b| i.media = b)),
        "top_bar.item_background.keyboard" => done(flag(v).map(|b| i.keyboard = b)),
        "top_bar.item_background.bluetooth" => done(flag(v).map(|b| i.bluetooth = b)),
        "top_bar.item_background.stats" => done(flag(v).map(|b| i.stats = b)),
        "top_bar.item_background.microphone" => done(flag(v).map(|b| i.microphone = b)),
        _ => None,
    }
}

fn set_clock(s: &mut Settings, key: &str, v: &Value) -> Option<bool> {
    let c = &mut s.clock;
    match key {
        "clock.format" => done(match v {
            Value::Name(n) if !n.trim().is_empty() => {
                c.format = n.trim().to_string();
                Some(())
            }
            _ => None,
        }),
        "clock.seconds" => done(flag(v).map(|b| c.seconds = b)),
        "clock.date_format" => done(match v {
            Value::Name(n) => check_date_format(n).map(|d| c.date_format = d.to_string()),
            _ => None,
        }),
        _ => None,
    }
}

fn set_dock(s: &mut Settings, key: &str, v: &Value) -> Option<bool> {
    let d = &mut s.dock;
    match key {
        "dock.scale" => done(num_of(key, v).map(|n| d.scale = n as f32)),
        "dock.enabled" => done(flag(v).map(|b| d.enabled = b)),
        "dock.height_px" => done(num_of(key, v).map(|n| d.height_px = n as u32)),
        "dock.icon_px" => done(num_of(key, v).map(|n| d.icon_px = n as u32)),
        "dock.gap_px" => done(num_of(key, v).map(|n| d.gap_px = n as u32)),
        "dock.padding_px" => done(num_of(key, v).map(|n| d.padding_px = n as u32)),
        "dock.bottom_gap_px" => done(num_of(key, v).map(|n| d.bottom_gap_px = n as u32)),
        "dock.reveal_zone_px" => done(num_of(key, v).map(|n| d.reveal_zone_px = n as u32)),
        "dock.corner_radius" => done(num_of(key, v).map(|n| d.corner_radius = n as f32)),
        "dock.space" => done(choice::<DockSpace>(v).map(|c| d.space = c)),
        "dock.monitor" => done(choice::<DockMonitor>(v).map(|c| d.monitor = c)),
        "dock.hover_effect" => done(choice::<HoverEffect>(v).map(|c| d.hover_effect = c)),
        "dock.magnification" => done(num_of(key, v).map(|n| d.magnification = n as f32)),
        "dock.magnify_spread" => done(num_of(key, v).map(|n| d.magnify_spread = n as f32)),
        "dock.bounce" => done(flag(v).map(|b| d.bounce = b)),
        "dock.indicator_style" => done(choice::<IndicatorStyle>(v).map(|c| d.indicator_style = c)),
        "dock.indicator_color" => done(choice::<IndicatorColor>(v).map(|c| d.indicator_color = c)),
        "dock.multi_window_click" => {
            done(choice::<MultiWindowClick>(v).map(|c| d.multi_window_click = c))
        }
        "dock.hover_previews" => done(flag(v).map(|b| d.hover_previews = b)),
        "dock.label" => done(flag(v).map(|b| d.label = b)),
        "dock.label_weight" => done(choice::<LabelWeight>(v).map(|c| d.label_weight = c)),
        "dock.label_px" => done(num_of(key, v).map(|n| d.label_px = n as u32)),
        "dock.label_shadow" => done(flag(v).map(|b| d.label_shadow = b)),
        "dock.label_style" => done(choice::<LabelStyle>(v).map(|c| d.label_style = c)),
        "dock.label_offset_px" => done(num_of(key, v).map(|n| d.label_offset_px = n as u32)),
        "dock.show_running" => done(flag(v).map(|b| d.show_running = b)),
        "dock.start_button" => done(flag(v).map(|b| d.start_button = b)),
        "dock.pinned" => done(match v {
            Value::Pins(p) => {
                d.pinned = p.clone();
                Some(())
            }
            _ => None,
        }),
        "dock.jump_lists" => done(flag(v).map(|b| d.jump_lists = b)),
        "dock.jump_list_items" => done(num_of(key, v).map(|n| d.jump_list_items = n as u32)),
        "dock.stack_items" => done(num_of(key, v).map(|n| d.stack_items = n as u32)),
        "dock.recycle_bin" => done(flag(v).map(|b| d.recycle_bin = b)),
        _ => None,
    }
}

fn set_hot_corners(s: &mut Settings, key: &str, v: &Value) -> Option<bool> {
    let h = &mut s.hot_corners;
    match key {
        "hot_corners.top_left" => done(choice::<CornerAction>(v).map(|c| h.top_left = c)),
        "hot_corners.top_right" => done(choice::<CornerAction>(v).map(|c| h.top_right = c)),
        "hot_corners.bottom_left" => done(choice::<CornerAction>(v).map(|c| h.bottom_left = c)),
        "hot_corners.bottom_right" => done(choice::<CornerAction>(v).map(|c| h.bottom_right = c)),
        "hot_corners.delay_ms" => done(num_of(key, v).map(|n| h.delay_ms = n as u32)),
        _ => None,
    }
}

/// `motion.*`, `accent.*`, `switcher.*`, `launcher.*` and `apps.*`.
fn set_look(s: &mut Settings, key: &str, v: &Value) -> Option<bool> {
    match key {
        "motion.animations" => done(flag(v).map(|b| s.motion.animations = b)),
        "motion.speed" => done(num_of(key, v).map(|n| s.motion.speed = n as f32)),
        "motion.fps_ratio" => done(match v {
            Value::Ratios(r) => {
                s.motion.fps_ratio = clamped_ratios(r);
                Some(())
            }
            _ => None,
        }),
        "accent.color" => done(match v {
            Value::Name(n) => AccentColor::from_text(n.trim()).map(|c| s.accent.color = c),
            _ => None,
        }),
        "accent.highlights" => done(flag(v).map(|b| s.accent.highlights = b)),
        "switcher.enabled" => done(flag(v).map(|b| s.switcher.enabled = b)),
        "switcher.in_fullscreen" => done(flag(v).map(|b| s.switcher.in_fullscreen = b)),
        "launcher.enabled" => done(flag(v).map(|b| s.launcher.enabled = b)),
        "launcher.win_key" => done(flag(v).map(|b| s.launcher.win_key = b)),
        "launcher.file_search" => done(flag(v).map(|b| s.launcher.file_search = b)),
        "launcher.recent_files" => done(flag(v).map(|b| s.launcher.recent_files = b)),
        "launcher.history" => done(flag(v).map(|b| s.launcher.history = b)),
        "launcher.windows" => done(flag(v).map(|b| s.launcher.windows = b)),
        "launcher.commands" => done(flag(v).map(|b| s.launcher.commands = b)),
        "launcher.web_engine" => done(choice::<WebEngine>(v).map(|c| s.launcher.web_engine = c)),
        "apps.admin_windows" => done(flag(v).map(|b| s.apps.admin_windows = b)),
        _ => None,
    }
}

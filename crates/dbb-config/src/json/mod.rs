//! Hand-mapped JSON (the `serde_json::Value` pattern of glass-preview's `settings/json.rs`): nothing here can fail
//! on a bad value, only on text that is not a JSON object.

mod diff;
mod reader;
mod write;

use serde_json::{Map, Value};

use crate::store::Error;
use crate::{
    range, Accent, Apps, Clock, Dock, Glass, HotCorners, ItemBackground, Launcher, Motion, Num,
    Settings, Switcher, TopBar, MICROPHONE_IGNORE_DEFAULT,
};
use reader::{item_background, Reader};

pub(crate) use diff::apply_changes;
pub use diff::changed_keys;
pub use write::{to_json, to_value};

type Obj = Map<String, Value>;

/// The key of a per-monitor object that holds the value of the monitors without an entry.
const ALL_MONITORS: &str = "*";

/// The result of reading a file: the settings, plus one line per value that was replaced or clamped.
#[derive(Clone, Debug, PartialEq)]
pub struct Parsed {
    pub settings: Settings,
    pub warnings: Vec<String>,
}

/// Parses the text of `settings.json`. Unknown keys are ignored, missing keys take their default, a bad value takes
/// its default (a number outside its range is clamped); each of those adds a line to `warnings`. Only text that is
/// not a JSON object is an error.
pub fn parse(text: &str) -> Result<Parsed, Error> {
    let value: Value = serde_json::from_str(text).map_err(|e| Error::Json(e.to_string()))?;
    let Value::Object(root) = &value else {
        return Err(Error::NotObject);
    };
    let mut w = Vec::new();

    let glass = read_glass(root, &mut w);
    let top_bar = read_top_bar(root, &mut w);
    let dock = read_dock(root, &mut w);
    let clock = read_clock(root, &mut w);
    let motion = read_motion(root, &mut w);
    let accent = read_accent(root, &mut w);
    let switcher = read_switcher(root, &mut w);
    let launcher = read_launcher(root, &mut w);
    let apps = read_apps(root, &mut w);
    let hot_corners = read_hot_corners(root, &mut w);

    let mut r = Reader::root(root, &mut w);
    let monitors = r.choice("monitors");
    let start_at_signin = r.flag("start_at_signin", false);

    let settings = Settings {
        glass,
        top_bar,
        dock,
        clock,
        motion,
        accent,
        switcher,
        launcher,
        apps,
        hot_corners,
        monitors,
        start_at_signin,
    };
    Ok(Parsed {
        settings,
        warnings: w,
    })
}

/// The `glass` section.
fn read_glass(root: &Obj, w: &mut Vec<String>) -> Glass {
    let mut r = Reader::section(root, "glass", w);
    Glass {
        mode: r.choice("mode"),
        appearance: r.float("appearance", &range::GLASS_APPEARANCE),
        scheme: r.choice("scheme"),
        opacity: r.float("opacity", &range::GLASS_OPACITY),
        edge_dark: r.float("edge_dark", &range::GLASS_EDGE_DARK),
        blur: r.float("blur", &range::GLASS_BLUR),
        refraction: r.float("refraction", &range::GLASS_REFRACTION),
    }
}

/// The `top_bar` section, with the legacy `ui.scale` and the `item_background` object.
fn read_top_bar(root: &Obj, w: &mut Vec<String>) -> TopBar {
    // Before `top_bar.scale` and `dock.scale` there was one `ui.scale`: a file that has it and no `top_bar.scale`
    // keeps that size for the top bar (the dock takes its own default).
    let mut r = Reader::section(root, "ui", w);
    let legacy = r
        .get("scale")
        .is_some()
        .then(|| r.float("scale", &range::TOP_BAR_SCALE));

    let d = TopBar::default();
    let mut r = Reader::section(root, "top_bar", w);
    let top_bar = TopBar {
        enabled: r.flag("enabled", d.enabled),
        scale: r.float(
            "scale",
            &Num {
                default: legacy.map_or(f64::from(d.scale), f64::from),
                ..range::TOP_BAR_SCALE
            },
        ),
        height_px: r.px("height_px", &range::TOP_BAR_HEIGHT_PX),
        window_title: r.flag("window_title", d.window_title),
        notification_icon: r.flag("notification_icon", d.notification_icon),
        media: r.flag("media", d.media),
        media_artist: r.flag("media_artist", d.media_artist),
        media_cover: r.flag("media_cover", d.media_cover),
        media_volume: r.flag("media_volume", d.media_volume),
        display: r.flag("display", d.display),
        volume: r.flag("volume", d.volume),
        volume_apps: r.flag("volume_apps", d.volume_apps),
        volume_switch: r.flag("volume_switch", d.volume_switch),
        volume_hidden: r.strings("volume_hidden"),
        microphone: r.flag("microphone", d.microphone),
        microphone_show: r.choice("microphone_show"),
        microphone_hotkey: r.hotkey("microphone_hotkey", &d.microphone_hotkey),
        microphone_hidden: r.strings("microphone_hidden"),
        microphone_ignore: r.file_names("microphone_ignore", MICROPHONE_IGNORE_DEFAULT),
        network: r.flag("network", d.network),
        battery: r.flag("battery", d.battery),
        keyboard: r.flag("keyboard", d.keyboard),
        keyboard_label: r.choice("keyboard_label"),
        bluetooth: r.flag("bluetooth", d.bluetooth),
        stats: r.flag("stats", d.stats),
        stats_cpu: r.flag("stats_cpu", d.stats_cpu),
        stats_ram: r.flag("stats_ram", d.stats_ram),
        stats_gpu: r.flag("stats_gpu", d.stats_gpu),
        stats_gpu_temp: r.flag("stats_gpu_temp", d.stats_gpu_temp),
        stats_net: r.flag("stats_net", d.stats_net),
        stats_style: r.choice("stats_style"),
        stats_interval: r.px("stats_interval", &range::TOP_BAR_STATS_INTERVAL),
        tray: r.flag("tray", d.tray),
        tray_expanded: r.per_monitor("tray_expanded"),
        background: r.flag("background", d.background),
        background_opacity: r.px("background_opacity", &range::TOP_BAR_BACKGROUND_OPACITY),
        item_background: ItemBackground::default(),
    };
    TopBar {
        item_background: item_background(root, w),
        ..top_bar
    }
}

/// The `dock` section.
fn read_dock(root: &Obj, w: &mut Vec<String>) -> Dock {
    let d = Dock::default();
    let mut r = Reader::section(root, "dock", w);
    Dock {
        enabled: r.flag("enabled", d.enabled),
        scale: r.float("scale", &range::DOCK_SCALE),
        height_px: r.px("height_px", &range::DOCK_HEIGHT_PX),
        icon_px: r.px("icon_px", &range::DOCK_ICON_PX),
        gap_px: r.px("gap_px", &range::DOCK_GAP_PX),
        padding_px: r.px("padding_px", &range::DOCK_PADDING_PX),
        bottom_gap_px: r.px("bottom_gap_px", &range::DOCK_BOTTOM_GAP_PX),
        reveal_zone_px: r.px("reveal_zone_px", &range::DOCK_REVEAL_ZONE_PX),
        corner_radius: r.float("corner_radius", &range::DOCK_CORNER_RADIUS),
        space: r.choice("space"),
        monitor: r.choice("monitor"),
        hover_effect: r.choice("hover_effect"),
        magnification: r.float("magnification", &range::DOCK_MAGNIFICATION),
        magnify_spread: r.float("magnify_spread", &range::DOCK_MAGNIFY_SPREAD),
        bounce: r.flag("bounce", d.bounce),
        indicator_style: r.choice("indicator_style"),
        indicator_color: r.choice("indicator_color"),
        multi_window_click: r.choice("multi_window_click"),
        hover_previews: r.flag("hover_previews", d.hover_previews),
        label: r.flag("label", d.label),
        label_weight: r.choice("label_weight"),
        label_px: r.px("label_px", &range::DOCK_LABEL_PX),
        label_shadow: r.flag("label_shadow", d.label_shadow),
        label_style: r.choice("label_style"),
        label_offset_px: r.px("label_offset_px", &range::DOCK_LABEL_OFFSET_PX),
        show_running: r.flag("show_running", d.show_running),
        start_button: r.flag("start_button", d.start_button),
        pinned: r.pins("pinned"),
        pins_imported: r.flag("pins_imported", d.pins_imported),
        windows_pins: r.strings("windows_pins"),
        unpinned: r.strings("unpinned"),
        jump_lists: r.flag("jump_lists", d.jump_lists),
        jump_list_items: r.px("jump_list_items", &range::DOCK_JUMP_LIST_ITEMS),
        stacks: r.stacks("stacks"),
        stack_items: r.px("stack_items", &range::DOCK_STACK_ITEMS),
        recycle_bin: r.flag("recycle_bin", d.recycle_bin),
    }
}

/// The `clock` section.
fn read_clock(root: &Obj, w: &mut Vec<String>) -> Clock {
    let d = Clock::default();
    let mut r = Reader::section(root, "clock", w);
    Clock {
        format: r.text("format", &d.format),
        seconds: r.flag("seconds", d.seconds),
        date_format: r.date_format("date_format", &d.date_format),
    }
}

/// The `motion` section.
fn read_motion(root: &Obj, w: &mut Vec<String>) -> Motion {
    let d = Motion::default();
    let mut r = Reader::section(root, "motion", w);
    Motion {
        animations: r.flag("animations", d.animations),
        speed: r.float("speed", &range::MOTION_SPEED),
        fps_ratio: r.ratios("fps_ratio"),
    }
}

/// The `accent` section.
fn read_accent(root: &Obj, w: &mut Vec<String>) -> Accent {
    let d = Accent::default();
    let mut r = Reader::section(root, "accent", w);
    Accent {
        color: r.accent("color"),
        highlights: r.flag("highlights", d.highlights),
    }
}

/// The `switcher` section.
fn read_switcher(root: &Obj, w: &mut Vec<String>) -> Switcher {
    let d = Switcher::default();
    let mut r = Reader::section(root, "switcher", w);
    Switcher {
        enabled: r.flag("enabled", d.enabled),
        in_fullscreen: r.flag("in_fullscreen", d.in_fullscreen),
    }
}

/// The `launcher` section. `pinned` stays `None` while the file has no such key.
fn read_launcher(root: &Obj, w: &mut Vec<String>) -> Launcher {
    let d = Launcher::default();
    let mut r = Reader::section(root, "launcher", w);
    Launcher {
        enabled: r.flag("enabled", d.enabled),
        win_key: r.flag("win_key", d.win_key),
        file_search: r.flag("file_search", d.file_search),
        recent_files: r.flag("recent_files", d.recent_files),
        history: r.flag("history", d.history),
        windows: r.flag("windows", d.windows),
        commands: r.flag("commands", d.commands),
        web_engine: r.choice("web_engine"),
        pinned: r.pins_opt("pinned"),
    }
}

/// The `hot_corners` section.
fn read_hot_corners(root: &Obj, w: &mut Vec<String>) -> HotCorners {
    let mut r = Reader::section(root, "hot_corners", w);
    HotCorners {
        top_left: r.choice("top_left"),
        top_right: r.choice("top_right"),
        bottom_left: r.choice("bottom_left"),
        bottom_right: r.choice("bottom_right"),
        delay_ms: r.px("delay_ms", &range::HOT_CORNER_DELAY_MS),
    }
}

/// The `apps` section.
fn read_apps(root: &Obj, w: &mut Vec<String>) -> Apps {
    let d = Apps::default();
    let mut r = Reader::section(root, "apps", w);
    Apps {
        admin_windows: r.flag("admin_windows", d.admin_windows),
    }
}

#[cfg(test)]
mod tests;

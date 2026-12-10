use super::*;
use crate::{
    Accent, AccentColor, Choice, CornerAction, DockMonitor, DockSpace, FpsRatio, GlassMode,
    HoverEffect, IndicatorColor, IndicatorStyle, KeyboardLabel, KnownFolder, LabelStyle,
    LabelWeight, MicShow, Monitors, MultiWindowClick, Pin, Scheme, Stack, StackSort, StatsStyle,
    Switcher, TrayExpanded,
};

mod audio;
mod diff;
mod extras;
mod fps;
mod items;
mod keys;
mod launcher;
mod values;

fn pin(aumid: Option<&str>, path: Option<&str>) -> Pin {
    Pin {
        aumid: aumid.map(Into::into),
        path: path.map(Into::into),
        ..Pin::default()
    }
}

#[test]
fn defaults_match_the_table() {
    let s = Settings::default();
    assert_eq!(s.glass.mode, GlassMode::Dwm);
    assert_eq!(s.glass.appearance, 0.5);
    assert_eq!(s.glass.scheme, Scheme::Auto);
    assert_eq!(s.glass.opacity, 1.0);
    assert!(
        s.top_bar.enabled
            && s.top_bar.window_title
            && s.top_bar.notification_icon
            && s.top_bar.display
            && s.top_bar.volume
            && s.top_bar.network
            && s.top_bar.battery
    );
    assert_eq!(s.top_bar.height_px, 37);
    assert!(s.dock.enabled && s.dock.label && s.dock.show_running && !s.dock.pins_imported);
    assert!(!s.dock.start_button, "the Start button is off by default");
    assert_eq!((s.dock.height_px, s.dock.icon_px), (79, 56));
    assert_eq!(
        (s.dock.gap_px, s.dock.padding_px, s.dock.bottom_gap_px),
        (8, 18, 6)
    );
    assert_eq!(s.dock.space, DockSpace::Reserve);
    assert_eq!(s.dock.monitor, DockMonitor::Primary);
    assert_eq!(s.dock.hover_effect, HoverEffect::Magnify);
    assert_eq!(s.dock.magnification, 1.6);
    assert!(s.dock.pinned.is_empty());
    assert_eq!(s.clock.date_format, "ddd d MMM");
    assert_eq!(
        (s.clock.format.as_str(), s.clock.seconds),
        ("system", false)
    );
    assert_eq!(s.monitors, Monitors::All);
    assert!(!s.start_at_signin);
}

#[test]
fn empty_object_gives_defaults_without_warnings() {
    let p = parse("{}").unwrap();
    assert_eq!(p.settings, Settings::default());
    assert!(p.warnings.is_empty());
}

#[test]
fn defaults_survive_a_round_trip() {
    let text = to_json(&Settings::default());
    let p = parse(&text).unwrap();
    assert_eq!(p.settings, Settings::default());
    assert!(p.warnings.is_empty());
}

/// Every `top_bar` key set to something other than its default.
fn top_bar_with_every_key_changed() -> TopBar {
    TopBar {
        enabled: false,
        scale: 1.25,
        height_px: 40,
        window_title: false,
        notification_icon: false,
        media: false,
        media_artist: false,
        media_cover: false,
        media_volume: false,
        display: false,
        volume: false,
        volume_apps: false,
        volume_switch: false,
        volume_hidden: vec!["{0.0.0.00000000}.{a}".into()],
        microphone: false,
        microphone_show: MicShow::Always,
        microphone_hotkey: "Ctrl+Alt+M".into(),
        microphone_hidden: vec!["{0.0.1.00000000}.{b}".into()],
        microphone_ignore: vec!["better-mic.exe".into()],
        network: false,
        battery: false,
        keyboard: false,
        keyboard_label: KeyboardLabel::Name,
        bluetooth: false,
        stats: true,
        stats_cpu: false,
        stats_ram: true,
        stats_gpu: false,
        stats_gpu_temp: false,
        stats_net: true,
        stats_style: StatsStyle::Graph,
        stats_interval: 4,
        tray: true,
        tray_expanded: TrayExpanded {
            default: true,
            monitors: [(r"\\.\DISPLAY2".to_string(), false)].into_iter().collect(),
        },
        background: true,
        background_opacity: 35,
        item_background: ItemBackground {
            windows: true,
            app: true,
            clock: false,
            tray: true,
            display: true,
            volume: true,
            network: false,
            battery: true,
            bell: true,
            media: true,
            keyboard: true,
            bluetooth: true,
            stats: true,
            microphone: true,
        },
    }
}

#[test]
fn every_key_survives_a_round_trip() {
    let mut s = Settings::default();
    s.glass.mode = GlassMode::Refraction;
    s.glass.appearance = 0.25;
    s.glass.scheme = Scheme::Dark;
    s.glass.opacity = 0.8;
    s.glass.edge_dark = 0.3;
    s.glass.blur = 1.5;
    s.glass.refraction = 0.25;
    s.top_bar = top_bar_with_every_key_changed();
    s.dock = Dock {
        enabled: false,
        scale: 0.9,
        height_px: 90,
        icon_px: 64,
        gap_px: 10,
        padding_px: 14,
        bottom_gap_px: 8,
        reveal_zone_px: 12,
        corner_radius: 0.5,
        space: DockSpace::Autohide,
        monitor: DockMonitor::Follow,
        hover_effect: HoverEffect::Lift,
        magnification: 1.8,
        magnify_spread: 3.5,
        bounce: false,
        indicator_style: IndicatorStyle::Dot,
        indicator_color: IndicatorColor::Accent,
        multi_window_click: MultiWindowClick::Recent,
        hover_previews: false,
        label: false,
        label_weight: LabelWeight::Bold,
        label_px: 16,
        label_shadow: false,
        label_style: LabelStyle::Pill,
        label_offset_px: 9,
        show_running: false,
        start_button: true,
        pinned: vec![
            Pin {
                aumid: Some("Microsoft.WindowsTerminal_8wekyb3d8bbwe!App".into()),
                name: Some("Terminal".into()),
                ..Pin::default()
            },
            Pin {
                path: Some(r"C:\Program Files\App\app.exe".into()),
                args: Some("--x \"y\"".into()),
                ..Pin::default()
            },
        ],
        pins_imported: true,
        windows_pins: vec!["aumid:a!b".into(), r"path:c:\app\app.exe".into()],
        unpinned: vec!["aumid:x.y".into()],
        jump_lists: false,
        jump_list_items: 3,
        stacks: extras::sample_stacks(),
        stack_items: 40,
        recycle_bin: false,
    };
    s.hot_corners = extras::sample_corners();
    s.clock = Clock {
        format: "HH:mm".into(),
        seconds: true,
        date_format: "none".into(),
    };
    s.motion = Motion {
        animations: false,
        speed: 1.75,
        fps_ratio: FpsRatio {
            default: 0.75,
            monitors: [(r"\\.\DISPLAY1".to_string(), 0.5)].into_iter().collect(),
        },
    };
    s.accent = Accent {
        color: AccentColor::Rgb([0xff, 0x88, 0x00]),
        highlights: true,
    };
    s.switcher = Switcher {
        enabled: true,
        in_fullscreen: true,
    };
    s.apps.admin_windows = true;
    s.monitors = Monitors::Primary;
    s.start_at_signin = true;
    let p = parse(&to_json(&s)).unwrap();
    assert!(p.warnings.is_empty(), "{:?}", p.warnings);
    assert_eq!(p.settings, s);
}

#[test]
fn floats_print_short_and_do_not_drift() {
    let mut s = Settings::default();
    s.glass.appearance = 0.1;
    s.dock.magnification = 1.3;
    let text = to_json(&s);
    assert!(text.contains("\"appearance\": 0.1,"), "{text}");
    assert!(text.contains("\"magnification\": 1.3,"), "{text}");
    assert_eq!(parse(&text).unwrap().settings, s);
}

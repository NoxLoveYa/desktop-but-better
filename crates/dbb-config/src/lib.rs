//! Settings of the shell (`docs/shell-design.md` 7): the full key table, defaults, a tolerant parse and an atomic
//! write. Shared by `dbb-shell` and `dbb-settings`. Pure: no `windows` crate (the folder comes from `LOCALAPPDATA`),
//! so everything here is tested on any OS. The change-notification handle of 7.1 lives in `dbb-shell`
//! (`settings_watch.rs`); this crate gives it `reload` and `changed_keys`.
//!
//! File: `%LOCALAPPDATA%\desktop-but-better\settings.json`, nested objects (`"dock": { "icon_px": 56 }` is the key
//! `dock.icon_px`). Unknown keys are ignored and kept on write; a missing key takes its default; a value of the
//! wrong type or an unknown name takes its default with a warning; a number outside its range is clamped with a
//! warning.

// The settings `json!` tree in `json/write.rs` now holds both sides' keys and outgrows the default limit of 128.
#![recursion_limit = "256"]

mod accent;
mod choices;
mod fps_ratio;
pub mod hotkey;
mod json;
mod launcher;
pub mod preset;
mod release;
mod store;

pub use accent::AccentColor;
pub use choices::*;
pub use fps_ratio::{
    clamp_ratio, effective_ratio, refresh_or_assumed, target_fps, FpsRatio, ASSUMED_REFRESH_HZ,
    MIN_FPS,
};

/// Keys whose object is one value: its own keys are device names (`\\.\DISPLAY1`, with dots), not settings keys. Walks
/// that flatten the settings into dotted leaves (`json::diff`, `preset::tree`) stop at these.
pub(crate) const LEAF_OBJECTS: [&str; 2] = ["top_bar.tray_expanded", "motion.fps_ratio"];
pub use json::{changed_keys, parse, to_json, to_value, Parsed};
pub use launcher::Launcher;
pub use release::{load_or_seed, release_defaults, seed_first_run, RELEASE_DEFAULTS_JSON};
pub use store::{
    atomic_write, load, reload, remove_stale_temp_files, settings_dir, settings_path, update,
    update_keys, Error,
};

/// File format version, written as `"version"`. Reading ignores it (every key is optional); it is there for a later
/// migration.
pub const FILE_VERSION: i64 = 1;

/// Range and default of a number key. The settings window uses it for its sliders, so the two never disagree.
#[derive(Clone, Copy, Debug)]
pub struct Num {
    pub min: f64,
    pub max: f64,
    pub default: f64,
}

impl Num {
    const fn new(min: f64, max: f64, default: f64) -> Self {
        Self { min, max, default }
    }
}

/// One `Num` per number key (`min..=max`, default). Pixel values are at 100 % scale.
pub mod range {
    use super::Num;

    pub const GLASS_APPEARANCE: Num = Num::new(0.0, 1.0, 0.5);
    pub const GLASS_OPACITY: Num = Num::new(0.0, 1.0, 1.0);
    /// The darkened outline of the look doc (`edge_dark`): 0 off, 0.5 default.
    pub const GLASS_EDGE_DARK: Num = Num::new(0.0, 1.0, 0.5);
    /// Size of the top bar: every pixel size of the bar (and every fixed one in it) is multiplied by it at layout time,
    /// on top of the monitor's DPI. 1.0 is the design size. A file written before `top_bar.scale` existed carries this
    /// number as `ui.scale`; it is read as `top_bar.scale`.
    pub const TOP_BAR_SCALE: Num = Num::new(0.5, 1.5, 0.75);
    /// Size of the dock, the same way. The default gives a glass of about 47 px and icons of about 34 px at 100 %.
    pub const DOCK_SCALE: Num = Num::new(0.4, 1.5, 0.6);
    pub const TOP_BAR_HEIGHT_PX: Num = Num::new(24.0, 64.0, 37.0);
    /// How opaque the glass strip behind the top bar is, in percent (`top_bar.background_opacity`): 0 shows nothing, 100
    /// is the dock's glass.
    pub const TOP_BAR_BACKGROUND_OPACITY: Num = Num::new(0.0, 100.0, 70.0);
    pub const DOCK_HEIGHT_PX: Num = Num::new(40.0, 128.0, 79.0);
    pub const DOCK_ICON_PX: Num = Num::new(24.0, 112.0, 56.0);
    /// Maximum scale of the hovered icon under `dock.hover_effect = "magnify"`. Default is [U: tune].
    pub const DOCK_MAGNIFICATION: Num = Num::new(1.1, 2.0, 1.6);
    /// Gap between two icons (6.1: 8 px).
    pub const DOCK_GAP_PX: Num = Num::new(0.0, 32.0, 8.0);
    /// Padding left and right of the icons inside the glass (6.1: 12 px).
    pub const DOCK_PADDING_PX: Num = Num::new(0.0, 48.0, 18.0);
    /// Distance from the dock glass to the bottom edge of the monitor (6.1: 6 px).
    pub const DOCK_BOTTOM_GAP_PX: Num = Num::new(0.0, 48.0, 6.0);
    /// Height of the band along the bottom edge where the cursor brings an auto-hiding dock up
    /// (`dock.reveal_zone_px`, logical pixels at the monitor's DPI).
    pub const DOCK_REVEAL_ZONE_PX: Num = Num::new(1.0, 40.0, 8.0);
    /// Text size of the dock's name label, before `dock.scale`.
    pub const DOCK_LABEL_PX: Num = Num::new(9.0, 24.0, 13.0);
    /// Gap between the name label and the icon under it, before `dock.scale`.
    pub const DOCK_LABEL_OFFSET_PX: Num = Num::new(0.0, 32.0, 4.0);
    /// Blur on top of `glass.appearance` (`GlassParams::blur_scale`).
    pub const GLASS_BLUR: Num = Num::new(0.0, 2.0, 1.0);
    /// Factor on the lens bending of the refraction glass.
    pub const GLASS_REFRACTION: Num = Num::new(0.0, 2.0, 1.0);
    /// Corner radius of the dock as a fraction of the glass height. 0.375 is `(glass_h * 3 + 4) / 8`.
    pub const DOCK_CORNER_RADIUS: Num = Num::new(0.25, 0.5, 0.375);
    /// How far the magnification reaches, in icon pitches.
    pub const DOCK_MAGNIFY_SPREAD: Num = Num::new(1.5, 4.0, 2.5);
    /// Speed of the dock and menu animations (`motion.speed`).
    pub const MOTION_SPEED: Num = Num::new(0.5, 2.0, 1.0);
    /// Share of a monitor's refresh rate the animations may draw (`motion.fps_ratio`, per monitor); 1 is one frame per refresh of that monitor, the default is half.
    pub const MOTION_FPS_RATIO: Num = Num::new(0.25, 1.0, 0.5);
    /// Seconds between two samples of the stats item (`top_bar.stats_interval`, whole seconds).
    pub const TOP_BAR_STATS_INTERVAL: Num = Num::new(1.0, 5.0, 2.0);
}

/// `top_bar.microphone_ignore` when the file says nothing: NVIDIA Container holds the microphone all the time
/// (`docs/audio-items.md` D12). The same list as `dbb_win::audio::mic::DEFAULT_IGNORE` (a test in `dbb-settings` holds
/// the two together).
pub const MICROPHONE_IGNORE_DEFAULT: &[&str] = &["nvcontainer.exe"];

/// The longest `clock.date_format`, in characters.
pub const DATE_FORMAT_MAX_CHARS: usize = 32;
/// `clock.date_format` when the file says nothing (a `GetDateFormatEx` picture).
pub const DATE_FORMAT_DEFAULT: &str = "ddd d MMM";

/// A `clock.date_format` as the file and the settings window accept it: trimmed, 1 to 32 characters, no control
/// characters. `"none"` is a valid value (no date). `None` for anything else.
pub fn check_date_format(s: &str) -> Option<&str> {
    let s = s.trim();
    let ok = !s.is_empty()
        && s.chars().count() <= DATE_FORMAT_MAX_CHARS
        && !s.chars().any(char::is_control);
    ok.then_some(s)
}

/// `glass.*`
#[derive(Clone, Debug, PartialEq)]
pub struct Glass {
    pub mode: GlassMode,
    /// 0 clear .. 1 frosted. Presets 0, 0.25, 0.5, 0.75, 1 in the menus.
    pub appearance: f32,
    pub scheme: Scheme,
    pub opacity: f32,
    pub edge_dark: f32,
    /// Blur on top of `appearance` (`range::GLASS_BLUR`, 1.0 is today's).
    pub blur: f32,
    /// Lens bending of the refraction glass, times today's (`range::GLASS_REFRACTION`).
    pub refraction: f32,
}

/// `top_bar.*`
#[derive(Clone, Debug, PartialEq)]
pub struct TopBar {
    pub enabled: bool,
    /// Size of the bar relative to the design size (`range::TOP_BAR_SCALE`).
    pub scale: f32,
    pub height_px: u32,
    /// Window title next to the app name in the left island.
    pub window_title: bool,
    pub notification_icon: bool,
    /// The media item (title, transport buttons, popover; `docs/media-player.md`).
    pub media: bool,
    /// The artist after the title. Used only while `media` is on.
    pub media_artist: bool,
    /// The cover art left of the title. Used only while `media` is on.
    pub media_cover: bool,
    /// The slider for the playing app's own volume after the media item's buttons. Used only while `media` is on; it is
    /// shown while the bar has room and the app has an audio session.
    pub media_volume: bool,
    /// The display status item (brightness, HDR and display mode in a popover) in the right group, left of the speaker.
    pub display: bool,
    /// The volume status item (speaker icon, wheel, popover) in the right group.
    pub volume: bool,
    /// The Apps section of the sound popover and its worker (`docs/audio-items.md` 8). Used only while `volume` is on.
    pub volume_apps: bool,
    /// Switching the output device from the sound popover through `IPolicyConfig`; off is the kill switch (read-only
    /// rows, no probe). Stays on this machine: never in presets.
    pub volume_switch: bool,
    /// Render endpoint ids the user hid from the sound popover's list. Stays on this machine: ids are per PC.
    pub volume_hidden: Vec<String>,
    /// The microphone item (icon, worker, popover) in the right group, left of the speaker.
    pub microphone: bool,
    /// When the microphone icon is in the bar. Used only while `microphone` is on.
    pub microphone_show: MicShow,
    /// The mute shortcut as text (`hotkey::parse`); empty is none. Stays on this machine: keyboards differ.
    pub microphone_hotkey: String,
    /// Capture endpoint ids the user hid from the microphone popover. Stays on this machine.
    pub microphone_hidden: Vec<String>,
    /// Image file names (lower case) that do not count as "using the microphone". Defaults to
    /// [`MICROPHONE_IGNORE_DEFAULT`]; an empty list is a choice. Stays on this machine.
    pub microphone_ignore: Vec<String>,
    /// The network status item (Wi-Fi bars, Ethernet, no connection; popover with the Wi-Fi list) in the right group.
    pub network: bool,
    /// The battery status item (icon and percentage; popover with the time left and the power mode) in the right group.
    /// Shown only on a machine that has a battery.
    pub battery: bool,
    /// The keyboard layout status item (the input language, right of the battery). It hides itself while one layout is
    /// installed.
    pub keyboard: bool,
    /// How the keyboard item names the layout. Used only while `keyboard` is on.
    pub keyboard_label: KeyboardLabel,
    /// The Bluetooth status item (radio switch and paired devices), on a PC with Bluetooth.
    pub bluetooth: bool,
    /// The system stats item (CPU, memory, GPU, GPU temperature, network speed). Off by default: it samples on a timer
    /// while it is on screen.
    pub stats: bool,
    /// CPU load in the stats item. The `stats_*` values are used only while `stats` is on.
    pub stats_cpu: bool,
    pub stats_ram: bool,
    pub stats_gpu: bool,
    pub stats_gpu_temp: bool,
    pub stats_net: bool,
    /// Numbers or small graphs.
    pub stats_style: StatsStyle,
    /// Seconds between two samples while the item is on screen (`range::TOP_BAR_STATS_INTERVAL`, whole seconds).
    pub stats_interval: u32,
    /// dbb hosts the notification area (off in the code defaults, on in the release defaults): apps' tray icons sit in the right group behind a
    /// chevron (and in a glass popover when they do not all fit). Needs the shell process to own a window of class
    /// `Shell_TrayWnd` (`docs/shell-design.md` 6.5).
    pub tray: bool,
    /// The tray icons are shown in the bar itself (the chevron points right, "hide"); off: only the chevron (it points
    /// left, "show"). Per monitor ([`TrayExpanded`]). Toggled by a click on the chevron, so it is stored here, not offered in
    /// the settings window.
    pub tray_expanded: TrayExpanded,
    /// A full-width glass strip behind the bar's content, in the current `glass.mode` (window glass or refraction). Off:
    /// the content sits on the wallpaper.
    pub background: bool,
    /// Opacity of that strip in percent (`range::TOP_BAR_BACKGROUND_OPACITY`), on top of `glass.opacity`.
    pub background_opacity: u32,
    /// A glass plate behind each element of the bar on its own, whatever `background` says (`top_bar.item_background.*`).
    pub item_background: ItemBackground,
}

/// `top_bar.tray_expanded`: whether each monitor's bar shows the tray icons, keyed by the monitor's device name
/// (`\\.\DISPLAY1`, as every per-monitor value of the shell). In the file it is an object (`"\\\\.\\DISPLAY1": true`, and
/// `"*"` for the default of the monitors that are not listed), or the single bool of an older file, which is the default
/// of every monitor.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TrayExpanded {
    /// The value of a monitor that has no entry of its own (false unless a file from before the per-monitor state said true).
    pub default: bool,
    pub monitors: std::collections::BTreeMap<String, bool>,
}

impl TrayExpanded {
    /// Whether the bar of `device` shows its icons.
    pub fn get(&self, device: &str) -> bool {
        self.monitors.get(device).copied().unwrap_or(self.default)
    }

    /// Sets `device`'s own entry. An entry that says what the default already says is dropped, so the file stays as small as
    /// the choices are.
    pub fn set(&mut self, device: &str, value: bool) {
        if value == self.default {
            self.monitors.remove(device);
        } else {
            self.monitors.insert(device.to_string(), value);
        }
    }
}

/// `top_bar.item_background.*`: which elements of the top bar get their own rounded glass plate (all off by default). The
/// plates are made in the current `glass.mode` and share `top_bar.background_opacity` with the full-width strip.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ItemBackground {
    /// The Windows glyph.
    pub windows: bool,
    /// The app name and the window title, as one plate.
    pub app: bool,
    pub clock: bool,
    /// The tray chevron.
    pub tray: bool,
    /// The display icon.
    pub display: bool,
    pub volume: bool,
    pub network: bool,
    /// The battery glyph and its percentage.
    pub battery: bool,
    pub bell: bool,
    /// The media item.
    pub media: bool,
    pub keyboard: bool,
    pub bluetooth: bool,
    /// The system stats item.
    pub stats: bool,
    /// The microphone item.
    pub microphone: bool,
}

impl ItemBackground {
    /// At least one element has a plate.
    pub fn any(&self) -> bool {
        self.windows
            || self.app
            || self.clock
            || self.tray
            || self.display
            || self.volume
            || self.network
            || self.battery
            || self.bell
            || self.media
            || self.keyboard
            || self.bluetooth
            || self.stats
            || self.microphone
    }
}

/// One pinned app. At least one of `aumid` and `path` is set (an entry with neither is dropped on read).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Pin {
    pub aumid: Option<String>,
    pub path: Option<String>,
    pub args: Option<String>,
    pub name: Option<String>,
}

/// `dock.*`
#[derive(Clone, Debug, PartialEq)]
pub struct Dock {
    pub enabled: bool,
    /// Size of the dock relative to the design size (`range::DOCK_SCALE`).
    pub scale: f32,
    pub height_px: u32,
    pub icon_px: u32,
    pub gap_px: u32,
    pub padding_px: u32,
    pub bottom_gap_px: u32,
    /// `dock.space = autohide`: how tall the band is in which the cursor brings the dock up (`range::DOCK_REVEAL_ZONE_PX`).
    pub reveal_zone_px: u32,
    /// Corner radius as a fraction of the glass height (`range::DOCK_CORNER_RADIUS`).
    pub corner_radius: f32,
    pub space: DockSpace,
    pub monitor: DockMonitor,
    pub hover_effect: HoverEffect,
    pub magnification: f32,
    /// How many icon pitches around the hovered icon grow with it (`range::DOCK_MAGNIFY_SPREAD`).
    pub magnify_spread: f32,
    /// A starting app bounces until its window appears.
    pub bounce: bool,
    /// The mark under a running app.
    pub indicator_style: IndicatorStyle,
    pub indicator_color: IndicatorColor,
    /// A click on an app with two or more windows.
    pub multi_window_click: MultiWindowClick,
    /// The pointer resting on a running app's icon shows its windows as live thumbnail cards above the icon
    /// (`docs/window-switching.md` 2.4b).
    pub hover_previews: bool,
    /// Name label above the hovered icon.
    pub label: bool,
    pub label_weight: LabelWeight,
    /// Text size of the label in pixels at 100 % (`range::DOCK_LABEL_PX`).
    pub label_px: u32,
    /// A soft shadow under the label text.
    pub label_shadow: bool,
    pub label_style: LabelStyle,
    /// Gap between the label and the icon in pixels at 100 % (`range::DOCK_LABEL_OFFSET_PX`).
    pub label_offset_px: u32,
    /// Show running apps that are not pinned.
    pub show_running: bool,
    /// A Start button (the Windows glyph) as the first item of the dock.
    pub start_button: bool,
    pub pinned: Vec<Pin>,
    /// Set by the first taskbar pin sync (kept from the one-time import it replaced).
    pub pins_imported: bool,
    /// Keys of the Windows taskbar pins that the last start-up sync put in `pinned` (the sync's record; not a
    /// preference).
    pub windows_pins: Vec<String>,
    /// Keys of Windows taskbar pins the user removed from the dock: the sync does not add them again while Windows
    /// still pins them.
    pub unpinned: Vec<String>,
}

/// `clock.*`
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Clock {
    /// `"system"` or a `GetTimeFormatEx` picture such as `"HH:mm"`.
    pub format: String,
    pub seconds: bool,
    /// `"none"` (no date) or a `GetDateFormatEx` picture (`check_date_format`).
    pub date_format: String,
}

/// `motion.*`
#[derive(Clone, Debug, PartialEq)]
pub struct Motion {
    /// Animations of the dock and the menus. Windows' "Animation effects" off wins over this.
    pub animations: bool,
    /// 0.5 slow .. 2 fast (`range::MOTION_SPEED`).
    pub speed: f32,
    /// Frame-rate limit of the animations per monitor, as a ratio of its refresh rate (`range::MOTION_FPS_RATIO`).
    /// Stays on this machine: never in presets, not in the release defaults.
    pub fps_ratio: FpsRatio,
}

/// `accent.*`
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Accent {
    pub color: AccentColor,
    /// Menus and the plates under hovered top bar items take the accent colour.
    pub highlights: bool,
}

/// `switcher.*` (`docs/window-switching.md` 3): the Alt+Tab switcher. Both keys stay on this machine, never in presets.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Switcher {
    /// Installs the low-level keyboard hook and replaces Windows' Alt+Tab.
    pub enabled: bool,
    /// Keeps the hook while a fullscreen app is in front (off: no hook at all during a fullscreen game).
    pub in_fullscreen: bool,
}

/// `apps.*` (`docs/window-switching.md` 2.8): how the shell treats the windows of other programs. Stays on this machine,
/// never in presets.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Apps {
    /// Bring windows of administrator programs (Task Manager) to the front, minimise and restore them through the opt-in
    /// elevated helper. Switching it on installs the helper (one UAC prompt); off removes it. Off by default.
    pub admin_windows: bool,
}

/// The whole file.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Settings {
    pub glass: Glass,
    pub top_bar: TopBar,
    pub dock: Dock,
    pub clock: Clock,
    pub motion: Motion,
    pub accent: Accent,
    pub switcher: Switcher,
    pub launcher: Launcher,
    pub apps: Apps,
    pub monitors: Monitors,
    /// Stored by the guard in `Run`, mirrored here.
    pub start_at_signin: bool,
}

impl Default for Glass {
    fn default() -> Self {
        Self {
            mode: GlassMode::default(),
            appearance: range::GLASS_APPEARANCE.default as f32,
            scheme: Scheme::default(),
            opacity: range::GLASS_OPACITY.default as f32,
            edge_dark: range::GLASS_EDGE_DARK.default as f32,
            blur: range::GLASS_BLUR.default as f32,
            refraction: range::GLASS_REFRACTION.default as f32,
        }
    }
}

impl Default for TopBar {
    fn default() -> Self {
        Self {
            enabled: true,
            scale: range::TOP_BAR_SCALE.default as f32,
            height_px: range::TOP_BAR_HEIGHT_PX.default as u32,
            window_title: true,
            notification_icon: true,
            media: true,
            media_artist: true,
            media_cover: true,
            media_volume: true,
            display: true,
            volume: true,
            volume_apps: true,
            volume_switch: true,
            volume_hidden: Vec::new(),
            microphone: true,
            microphone_show: MicShow::default(),
            microphone_hotkey: String::new(),
            microphone_hidden: Vec::new(),
            microphone_ignore: MICROPHONE_IGNORE_DEFAULT
                .iter()
                .map(|name| name.to_string())
                .collect(),
            network: true,
            battery: true,
            keyboard: true,
            keyboard_label: KeyboardLabel::default(),
            bluetooth: true,
            stats: false,
            stats_cpu: true,
            stats_ram: false,
            stats_gpu: true,
            stats_gpu_temp: true,
            stats_net: false,
            stats_style: StatsStyle::default(),
            stats_interval: range::TOP_BAR_STATS_INTERVAL.default as u32,
            tray: false,
            tray_expanded: TrayExpanded::default(),
            background: false,
            background_opacity: range::TOP_BAR_BACKGROUND_OPACITY.default as u32,
            item_background: ItemBackground::default(),
        }
    }
}

impl Default for Dock {
    fn default() -> Self {
        Self {
            enabled: true,
            scale: range::DOCK_SCALE.default as f32,
            height_px: range::DOCK_HEIGHT_PX.default as u32,
            icon_px: range::DOCK_ICON_PX.default as u32,
            gap_px: range::DOCK_GAP_PX.default as u32,
            padding_px: range::DOCK_PADDING_PX.default as u32,
            bottom_gap_px: range::DOCK_BOTTOM_GAP_PX.default as u32,
            reveal_zone_px: range::DOCK_REVEAL_ZONE_PX.default as u32,
            corner_radius: range::DOCK_CORNER_RADIUS.default as f32,
            space: DockSpace::default(),
            monitor: DockMonitor::default(),
            hover_effect: HoverEffect::default(),
            magnification: range::DOCK_MAGNIFICATION.default as f32,
            magnify_spread: range::DOCK_MAGNIFY_SPREAD.default as f32,
            bounce: true,
            indicator_style: IndicatorStyle::default(),
            indicator_color: IndicatorColor::default(),
            multi_window_click: MultiWindowClick::default(),
            hover_previews: true,
            label: true,
            label_weight: LabelWeight::default(),
            label_px: range::DOCK_LABEL_PX.default as u32,
            label_shadow: true,
            label_style: LabelStyle::default(),
            label_offset_px: range::DOCK_LABEL_OFFSET_PX.default as u32,
            show_running: true,
            start_button: false,
            pinned: Vec::new(),
            pins_imported: false,
            windows_pins: Vec::new(),
            unpinned: Vec::new(),
        }
    }
}

impl Default for Clock {
    fn default() -> Self {
        Self {
            format: "system".into(),
            seconds: false,
            date_format: DATE_FORMAT_DEFAULT.into(),
        }
    }
}

impl Default for Motion {
    fn default() -> Self {
        Self {
            animations: true,
            speed: range::MOTION_SPEED.default as f32,
            fps_ratio: FpsRatio::default(),
        }
    }
}

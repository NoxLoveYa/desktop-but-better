//! Settings of the shell (`docs/shell-design.md` 7): the full key table, defaults, a tolerant parse and an atomic
//! write. Shared by `dbb-shell` and `dbb-settings`. Pure: no `windows` crate (the folder comes from `LOCALAPPDATA`),
//! so everything here is tested on any OS. The change-notification handle of 7.1 lives in `dbb-shell`
//! (`settings_watch.rs`); this crate gives it `reload` and `changed_keys`.
//!
//! File: `%LOCALAPPDATA%\desktop-but-better\settings.json`, nested objects (`"dock": { "icon_px": 56 }` is the key
//! `dock.icon_px`). Unknown keys are ignored and kept on write; a missing key takes its default; a value of the
//! wrong type or an unknown name takes its default with a warning; a number outside its range is clamped with a
//! warning.

mod json;
pub mod preset;
mod store;

pub use json::{changed_keys, parse, to_json, to_value, Parsed};
pub use store::{atomic_write, load, reload, settings_dir, settings_path, update, Error};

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
    /// Text size of the dock's name label, before `dock.scale`.
    pub const DOCK_LABEL_PX: Num = Num::new(9.0, 24.0, 13.0);
    /// Gap between the name label and the icon under it, before `dock.scale`.
    pub const DOCK_LABEL_OFFSET_PX: Num = Num::new(0.0, 32.0, 4.0);
}

/// A key whose value is one of a few names. `from_name` is exact (lower case).
pub trait Choice: Copy + Default + 'static {
    const NAMES: &'static [&'static str];
    fn name(self) -> &'static str;
    fn from_name(s: &str) -> Option<Self>;
}

macro_rules! choice_enum {
    ($(#[$meta:meta])* $name:ident { $($(#[$vm:meta])* $var:ident => $s:literal),+ $(,)? } default $def:ident) => {
        $(#[$meta])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum $name { $($(#[$vm])* $var),+ }

        impl Default for $name {
            fn default() -> Self {
                Self::$def
            }
        }

        impl Choice for $name {
            const NAMES: &'static [&'static str] = &[$($s),+];

            fn name(self) -> &'static str {
                match self { $(Self::$var => $s),+ }
            }

            fn from_name(s: &str) -> Option<Self> {
                match s { $($s => Some(Self::$var),)+ _ => None }
            }
        }
    };
}

choice_enum! {
    /// `glass.mode`.
    GlassMode {
        /// Option B: the host backdrop brush (default).
        Dwm => "dwm",
        /// Our own refraction (M2).
        Refraction => "refraction",
    } default Dwm
}

choice_enum! {
    /// `glass.scheme`: light or dark text and veil.
    Scheme {
        Auto => "auto",
        Light => "light",
        Dark => "dark",
    } default Auto
}

choice_enum! {
    /// `dock.space`: what the dock does to the work area.
    DockSpace {
        /// Reserve the strip like the Windows taskbar (default).
        Reserve => "reserve",
        /// Float over windows (M3).
        Overlay => "overlay",
        /// Hide at the edge (M3).
        Autohide => "autohide",
    } default Reserve
}

choice_enum! {
    /// `dock.monitor`. W13 changes the default to `Follow`.
    DockMonitor {
        Primary => "primary",
        Follow => "follow",
        /// One dock on every monitor.
        All => "all",
    } default Primary
}

choice_enum! {
    /// `dock.hover_effect`.
    HoverEffect {
        Magnify => "magnify",
        /// 3 px up.
        Lift => "lift",
        /// 8 % scale on the hovered icon only.
        Grow => "grow",
        None => "none",
    } default Magnify
}

choice_enum! {
    /// `dock.label_weight`.
    LabelWeight {
        Regular => "regular",
        Semibold => "semibold",
        Bold => "bold",
    } default Regular
}

choice_enum! {
    /// `dock.label_style`.
    LabelStyle {
        /// Text and shadow on the wallpaper.
        Plain => "plain",
        /// A small translucent pill behind the text.
        Pill => "pill",
    } default Plain
}

choice_enum! {
    /// `monitors`: which monitors get a top bar.
    Monitors {
        All => "all",
        Primary => "primary",
    } default All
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
    /// The volume status item (speaker icon, wheel, popover) in the right group.
    pub volume: bool,
    /// The network status item (Wi-Fi bars, Ethernet, no connection; popover with the Wi-Fi list) in the right group.
    pub network: bool,
    /// The battery status item (icon and percentage; popover with the time left and the power mode) in the right group.
    /// Shown only on a machine that has a battery.
    pub battery: bool,
    /// dbb hosts the notification area (experimental, off by default): apps' tray icons sit in the right group behind a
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
    pub volume: bool,
    pub network: bool,
    /// The battery glyph and its percentage.
    pub battery: bool,
    pub bell: bool,
}

impl ItemBackground {
    /// At least one element has a plate.
    pub fn any(&self) -> bool {
        self.windows
            || self.app
            || self.clock
            || self.tray
            || self.volume
            || self.network
            || self.battery
            || self.bell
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
    pub space: DockSpace,
    pub monitor: DockMonitor,
    pub hover_effect: HoverEffect,
    pub magnification: f32,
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
}

/// The whole file.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Settings {
    pub glass: Glass,
    pub top_bar: TopBar,
    pub dock: Dock,
    pub clock: Clock,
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
            volume: true,
            network: true,
            battery: true,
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
            space: DockSpace::default(),
            monitor: DockMonitor::default(),
            hover_effect: HoverEffect::default(),
            magnification: range::DOCK_MAGNIFICATION.default as f32,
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
        }
    }
}

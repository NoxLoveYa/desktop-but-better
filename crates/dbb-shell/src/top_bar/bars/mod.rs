//! The state of the top bars and what they do (docs/shell-design.md 6.4, package W7b).
//!
//! [`TopBars`] holds, per monitor, the front app, the hover state, the last layout and the wallpaper ink, plus the one
//! clock text all bars share. The app (`app.rs`) owns one and forwards to it: `layout` where it used to lay a bar out,
//! `sync_fronts` when the window model reports a front app change, `refresh` after the look or the settings changed,
//! `request_wallpaper` when the picture behind the bars may have changed, and `on_message` for the messages and timers
//! of [`owns_message`]. Everything is event driven: the clock redraws once a minute (once a second with seconds) from a
//! one-shot timer aligned to the boundary; hover and clicks come from the input windows; the wallpaper is read by a
//! worker thread that posts its result. The worker prefers the captured desktop layer
//! (`dbb_win::desktop_layer::layer_luma`: a wallpaper program renders it, or the reported file is a placeholder) and
//! keeps the file's sample otherwise. The layer is read only when a read is requested (start, `SPI_SETDESKWALLPAPER`,
//! monitor or DPI change, a new strip size, display change, session unlock), never on a timer: the luma of an
//! animated or in-app slideshow wallpaper is that of those moments only.
//!
//! The code is in children: `top_bars` (the entry points of [`TopBars`]), `pointer` (the mouse, the tray icons' gestures, what a
//! click does), `tray_state` (the tray row's state, the chevron's toggle and write), `tray_anim` (the row's motion: the
//! animator and the frames of the top bars' clock), `media_state` (the media item: what it draws, its cover and icon),
//! `present` (laying a bar out and placing it), `paint` (the content of a bar's window), `paint_tray` (the tray row's part
//! of it), `paint_media` (the media item's), `volume_slider` (the media item's volume slider: its watcher, drag and wheel), `plates` (plates, ink and the strip's line), `platform` (timers, Start). This
//! file holds the types and the slot numbers they share.

mod media_state;
mod paint;
mod paint_media;
mod paint_tray;
mod plates;
mod platform;
mod pointer;
mod present;
mod top_bars;
mod tray_anim;
mod tray_rects;
mod tray_state;
mod volume_slider;

pub use platform::{
    close_start, open_power_menu, open_start, open_windows_start, set_launcher_start,
    set_press_through, start_is_front, start_monitor,
};

use std::collections::HashMap;
use std::path::Path;
use std::sync::Mutex;

use dbb_win::tray::table::IconKey;
use dbb_win::{
    glyph::Glyph,
    text::{self, Shadow},
    wallpaper::Sample,
};
use media_state::MediaDraw;
use windows::Win32::UI::WindowsAndMessaging::WM_TIMER;

use super::compose::{Frame, Inputs, Item, Measure};
use super::input::{self, Button};
use super::style::Ink;
use super::tray_motion::live;
use super::tray_row::{Gestures, MAX_INLINE};
use crate::anim::FrameLimit;
use crate::apps::{AppId, Hwnd};
use crate::bar::Rect;
use crate::tray::IconView;
use crate::volume;
use tray_anim::BarMotion;
pub(crate) use tray_anim::TrayClock;

/// The time or the locale changed (`WM_TIMECHANGE`, `WM_SETTINGCHANGE` "intl"): the app posts it. Well above the
/// `msgs` block (1 to 0x16) and the dock's block (`dock::wm`, 0x40 to 0x49). All ids are in `msgs::APP_MESSAGES`.
pub const WM_APP_CLOCK: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 0x60;
/// The clock's one-shot timer (timer ids: `msgs` 1 to 10, the dock 0x40 and 0x41; all in `msgs::APP_TIMERS`).
pub const TIMER_CLOCK: usize = 0x60;
/// The one-shot timer of the Start check.
pub const TIMER_START: usize = 0x61;
/// A wallpaper read that failed is tried once more after this timer (a picture that was being written).
pub const TIMER_WALLPAPER: usize = 0x62;
/// The pointer rested on a tray icon in the bar: its tip (or `NIN_POPUPOPEN`) comes now.
pub const TIMER_TRAY_DWELL: usize = 0x63;
/// The wallpaper changed (`wParam` = [`WALLPAPER_CHANGED`], posted by the app on `SPI_SETDESKWALLPAPER`) or the worker
/// is done (`wParam` = [`WALLPAPER_READ`]).
pub const WM_APP_WALLPAPER: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 0x61;
/// One frame of the top bars' clock (`WPARAM`/`LPARAM`: `dbb_win::frame_clock::Frame`), posted only while a tray row moves.
/// (`WM_APP + 0x62` is `apps::names::WM_APP_NAMES`.)
pub const WM_APP_TRAY_FRAME: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 0x64;
pub const WALLPAPER_CHANGED: usize = 0;
pub const WALLPAPER_READ: usize = 1;
const WALLPAPER_RETRY_MS: u32 = 1500;

// Slots in the window's content model (`glass_window::content`): text labels, image and quads each have their own.
const TEXT_NAME: usize = 0;
const TEXT_TITLE: usize = 1;
const TEXT_CLOCK: usize = 2;
const TEXT_BATTERY: usize = 3;
const TEXT_MEDIA_TITLE: usize = 4;
const TEXT_MEDIA_ARTIST: usize = 5;
/// Quad slots 0 to 7 are the plates, in [`ITEMS`] order.
const QUAD_LOGO: usize = 8;
const QUAD_BELL: usize = 9;
const QUAD_LOGO_SHADOW: usize = 10;
const QUAD_BELL_SHADOW: usize = 11;
const QUAD_VOLUME: usize = 12;
const QUAD_VOLUME_SHADOW: usize = 13;
const QUAD_NETWORK: usize = 14;
const QUAD_NETWORK_SHADOW: usize = 15;
const QUAD_BATTERY: usize = 16;
const QUAD_BATTERY_SHADOW: usize = 17;
const QUAD_TRAY: usize = 18;
const QUAD_TRAY_SHADOW: usize = 19;
/// The tray row's "more" item: its hover plate and its glyph.
const QUAD_MORE_PLATE: usize = 20;
const QUAD_MORE: usize = 21;
const QUAD_MORE_SHADOW: usize = 22;
/// The hairline along the bottom of the full-width strip.
const QUAD_STRIP_LINE: usize = 23;
/// The media item: the hover plates of its four parts (info, previous, play/pause, next), the cover (the picture, or the plate
/// of the app's icon or the note), the app's icon and the note, then the glyphs of the buttons, each with its shadow.
const QUAD_MEDIA_PLATE: usize = 24;
const QUAD_MEDIA_COVER: usize = 28;
const QUAD_MEDIA_ICON: usize = 29;
const QUAD_MEDIA_NOTE: usize = 30;
const QUAD_MEDIA_NOTE_SHADOW: usize = 31;
const QUAD_MEDIA_PREV: usize = 32;
const QUAD_MEDIA_PREV_SHADOW: usize = 33;
const QUAD_MEDIA_PLAY: usize = 34;
const QUAD_MEDIA_PLAY_SHADOW: usize = 35;
const QUAD_MEDIA_NEXT: usize = 36;
const QUAD_MEDIA_NEXT_SHADOW: usize = 37;
/// The media item's volume slider: its hover plate, the track, the filled part and the knob; then the divider between the
/// item and the tray row.
const QUAD_MEDIA_VOLUME_PLATE: usize = 38;
const QUAD_MEDIA_VOLUME_TRACK: usize = 39;
const QUAD_MEDIA_VOLUME_FILL: usize = 40;
const QUAD_MEDIA_VOLUME_KNOB: usize = 41;
const QUAD_MEDIA_DIVIDER: usize = 42;
/// The tray icons drawn in the bar: icon `n` has the hover plate `QUAD_TRAY_PLATE + n` and the picture `QUAD_TRAY_ICON + n`
/// (image `IMAGE_TRAY_ICON + n`), `n < MAX_INLINE`.
const QUAD_TRAY_PLATE: usize = 100;
const QUAD_TRAY_ICON: usize = 200;
const IMAGE_LOGO: usize = 0;
const IMAGE_BELL: usize = 1;
const IMAGE_VOLUME: usize = 2;
const IMAGE_NETWORK: usize = 3;
const IMAGE_BATTERY: usize = 4;
const IMAGE_TRAY: usize = 5;
const IMAGE_MORE: usize = 6;
/// The media item's pictures: the cover, the app's icon and the note, then the three buttons' glyphs.
const IMAGE_MEDIA_COVER: usize = 7;
const IMAGE_MEDIA_ICON: usize = 8;
const IMAGE_MEDIA_NOTE: usize = 9;
const IMAGE_MEDIA_PREV: usize = 10;
const IMAGE_MEDIA_PLAY: usize = 11;
const IMAGE_MEDIA_NEXT: usize = 12;
const IMAGE_TRAY_ICON: usize = 100;
/// Plates under text and glyphs (content sits at 100 and up).
const Z_PLATE: i32 = 100;
const Z_CONTENT: i32 = 110;
/// The soft shadow of the text; the glyphs get the same shift as a hard copy.
const TEXT_SHADOW: Shadow = Shadow {
    offset: [0, 1],
    blur: 2,
};

const ITEMS: [Item; 8] = [
    Item::Logo,
    Item::AppName,
    Item::Clock,
    Item::Bell,
    Item::Volume,
    Item::Network,
    Item::Battery,
    Item::Tray,
];

/// Whether `msg` (with the `wParam` of a `WM_TIMER`) is one of the top bar's. Mouse input is not: it arrives as the
/// forwarded input message and the app routes it to [`TopBars::on_mouse`].
pub fn owns_message(msg: u32, wp: usize) -> bool {
    msg == WM_APP_CLOCK
        || msg == WM_APP_WALLPAPER
        || msg == WM_APP_TRAY_FRAME
        || (msg == WM_TIMER
            && (wp == TIMER_CLOCK
                || wp == TIMER_START
                || wp == TIMER_WALLPAPER
                || wp == TIMER_TRAY_DWELL))
}

/// What a worker read of the wallpaper under one bar's strip, and what it was asked.
struct WallpaperRead {
    device: String,
    monitor: Rect,
    strip_h: i32,
    reading: Reading,
}

/// Where the luma under a strip came from: the captured desktop layer (a wallpaper program renders it, or the reported
/// file is a placeholder), or the decoded wallpaper file.
#[derive(Debug, PartialEq)]
enum Reading {
    /// `file`: the name (no directory) of the file `IDesktopWallpaper` reported, for the log.
    Layer {
        luma: f32,
        file: Option<String>,
    },
    File(Sample),
}

impl Reading {
    fn luma(&self) -> Option<f32> {
        match self {
            Self::Layer { luma, .. } => Some(*luma),
            Self::File(s) => s.luma(),
        }
    }
}

/// The layer's luma wins when `layer` has one (it is given the reported file, if any); otherwise the file's sample
/// stays. `layer` is `dbb_win::desktop_layer::layer_luma` on the worker thread: it answers only for an app-rendered
/// layer or a placeholder file, and `None` when the capture failed.
fn select(file: Sample, layer: impl FnOnce(Option<&Path>) -> Option<f32>) -> Reading {
    let path = match &file {
        Sample::Picture { path, .. } => Some(path.as_path()),
        _ => None,
    };
    match layer(path) {
        Some(luma) => Reading::Layer {
            luma,
            file: path
                .and_then(|p| p.file_name())
                .map(|n| n.to_string_lossy().into_owned()),
        },
        None => Reading::File(file),
    }
}

/// The worker's result, picked up when it posts [`WALLPAPER_READ`].
static WALLPAPER_RESULT: Mutex<Vec<WallpaperRead>> = Mutex::new(Vec::new());

/// Text widths from GDI.
struct Gdi;

impl Measure for Gdi {
    fn image(&self, line: &str, style: text::TextStyle) -> Option<[i32; 2]> {
        text::measure(line, style)
            .ok()
            .map(|m| [m.size[0] as i32, m.size[1] as i32])
    }
}

/// The front app of a monitor as the bar shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FrontView {
    pub app: AppId,
    /// Its most recently active window on this monitor.
    pub window: Hwnd,
    pub name: String,
    pub title: String,
}

/// What a click does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    Start,
    DbbMenu,
    AppMenu,
    Calendar,
    Notifications,
    VolumePopover,
    NetworkPopover,
    BatteryPopover,
    /// The tray popover with every icon (the "more" item, and a right click on the chevron).
    TrayPopover,
    /// The chevron: the tray icons are shown or hidden.
    TrayToggle,
    /// The media item's cover or text: the media popover.
    MediaPopover,
    /// The media item's buttons: the command goes to the shown session.
    MediaPrevious,
    MediaPlayPause,
    MediaNext,
}

/// The click table (`shell-design.md` 6.4): the Windows glyph left Start, right the dbb menu; app name the app menu;
/// clock our calendar popover (W12); bell the notification centre; the speaker the volume popover, the network glyph
/// the network popover, the battery the battery popover; the tray chevron shows or hides the tray icons (left) or opens
/// the tray popover (right), and so does the "more" item (M3). A click on a tray icon is the app's, not in this table. The
/// media item's cover and text open its popover (either button); its three buttons send a command (left button only).
fn action(button: Button, item: Item) -> Option<Action> {
    match (button, item) {
        (_, Item::MediaInfo) => Some(Action::MediaPopover),
        (Button::Left, Item::MediaPrev) => Some(Action::MediaPrevious),
        (Button::Left, Item::MediaPlay) => Some(Action::MediaPlayPause),
        (Button::Left, Item::MediaNext) => Some(Action::MediaNext),
        (Button::Left, Item::Volume) => Some(Action::VolumePopover),
        (Button::Left, Item::Network) => Some(Action::NetworkPopover),
        (Button::Left, Item::Battery) => Some(Action::BatteryPopover),
        (Button::Left, Item::Tray) => Some(Action::TrayToggle),
        (Button::Right, Item::Tray) | (Button::Left, Item::TrayMore) => Some(Action::TrayPopover),
        (Button::Left, Item::Logo) => Some(Action::Start),
        (Button::Right, Item::Logo) => Some(Action::DbbMenu),
        (Button::Left, Item::AppName) => Some(Action::AppMenu),
        (Button::Left, Item::Clock) => Some(Action::Calendar),
        (Button::Left, Item::Bell) => Some(Action::Notifications),
        _ => None,
    }
}

/// Where a bar is: its window (= the strip) and the monitor, as the last layout put them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Geometry {
    window: Rect,
    /// The whole monitor, for the wallpaper under the strip.
    monitor: Rect,
    strip_h: i32,
    /// The layout DPI (`bar::ui_dpi`).
    dpi: u32,
}

/// The sizes of the glyph images in the window (0: none), so they are rasterised again only when the size changes.
#[derive(Clone, Copy, Default)]
struct GlyphPx {
    logo: u32,
    bell: u32,
    volume: u32,
    /// The speaker the volume image holds (its size is `volume`): another variant is rasterised again.
    volume_glyph: Option<Glyph>,
    network: u32,
    /// The glyph the network image holds (its size is `network`): another one is rasterised again.
    network_glyph: Option<Glyph>,
    battery: u32,
    /// The glyph the battery image holds (its size is `battery`): another one is rasterised again.
    battery_glyph: Option<Glyph>,
    tray: u32,
    /// The direction the chevron image holds (its size is `tray`): it turns when the icons are shown or hidden.
    tray_glyph: Option<Glyph>,
    /// The "more" item's glyph.
    more: u32,
    /// The media item's buttons and its note (0: none); the middle one has a drawing per state.
    media_prev: u32,
    media_play: u32,
    media_play_glyph: Option<Glyph>,
    media_next: u32,
    media_note: u32,
    /// What the media item's picture slots hold: the cover (hash and size, 0: none) and the app's icon (the address of its
    /// image, 0: none).
    media_cover: (u64, u32),
    media_icon: usize,
}

/// The tray row as the bars show it: the icons (the model's visible ones, in the order apps added them). Whether a bar shows
/// them or only the chevron is that bar's own ([`BarState::tray_shown`]).
#[derive(Clone, Debug, PartialEq, Eq)]
struct TrayView {
    icons: Vec<IconView>,
}

/// What of the tray row changes the picture of the bars: whether a bar shows the icons, how many icons there are (the "more"
/// item and the fit depend on it) and, of the icons that are drawn, which they are and which picture they have. The tip text,
/// the callback and the other fields of an icon are not in it: an app that refreshes its tip every second redraws nothing.
#[derive(Clone, Debug, PartialEq, Eq)]
struct TrayDraw {
    expanded: bool,
    count: usize,
    shown: Vec<(IconKey, Option<u64>)>,
}

/// The draw key of a tray row of which `drawn` icons fit on the widest bar (`None`: no chevron); `expanded`: some bar shows
/// the icons.
fn draw_key(view: Option<&TrayView>, drawn: usize, expanded: bool) -> Option<TrayDraw> {
    let v = view?;
    let n = if expanded { drawn.min(MAX_INLINE) } else { 0 };
    Some(TrayDraw {
        expanded,
        count: v.icons.len(),
        shown: v
            .icons
            .iter()
            .take(n)
            .map(|i| (i.key.clone(), i.image.as_ref().map(|p| p.hash)))
            .collect(),
    })
}

/// What the status items show: the glyphs and texts the settings and the system chose (`None`: no such item).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Status {
    /// The speaker the volume item shows; `None`: no item (the setting is off, or there is no output device).
    volume: Option<Glyph>,
    /// The glyph the network item shows; `None`: no item (the setting is off, or the network service does not answer).
    network: Option<Glyph>,
    /// The battery glyph and percentage; `None`: no item (the setting is off, or the machine has no battery).
    battery: Option<crate::battery::Item>,
    /// The tray row (`top_bar.tray` is on and a tray icon is visible); `None`: no chevron.
    tray: Option<TrayView>,
    /// The shown media session as the item draws it; `None`: no item (the setting is off or nothing is shown).
    media: Option<MediaDraw>,
}

struct BarState {
    /// The input window whose mouse messages are ours.
    input: isize,
    geometry: Option<Geometry>,
    pointer: input::State,
    /// What `frame` was made from.
    key: Option<Inputs>,
    frame: Option<Frame>,
    glyphs: GlyphPx,
    /// The ink the wallpaper under the strip asks for; `None` until it was read, or when it cannot be (the Windows
    /// theme decides then).
    ink: Option<Ink>,
    /// The hash of the picture each tray icon's image slot holds (0: none).
    tray_uploaded: Vec<u64>,
    /// Where the pointer was last seen in the window (`None`: outside it), to find what is under it after the layout changed.
    pos: Option<(i32, i32)>,
    /// Whether this bar shows the tray icons (`top_bar.tray_expanded` of its monitor): the chevron flips it at once, the
    /// settings file follows. A value of the file that is not the one last seen ([`BarState::tray_seen`]) replaces it, so an
    /// edit of the file wins and a toggle that has not been read back yet is not undone by an icon that comes in between.
    tray_shown: bool,
    /// This monitor's `top_bar.tray_expanded` as of the last [`TopBars::on_tray`].
    tray_seen: bool,
    /// How this bar's tray row moves when an icon comes or goes or the row is shown or hidden (its own run: a change on
    /// another monitor does not touch it).
    motion: BarMotion,
    /// The frame-rate limit of this bar's tray-row run (`motion.fps_ratio` of its monitor).
    limit: FrameLimit,
    /// The refresh rate of this bar's monitor as of its last layout (a display change lays the bars out again); 0: not known.
    refresh_hz: u32,
}

impl BarState {
    /// A bar that shows the tray icons or not (the file's value for its monitor).
    fn new(tray_expanded: bool) -> Self {
        Self {
            input: 0,
            geometry: None,
            pointer: input::State::default(),
            key: None,
            frame: None,
            glyphs: GlyphPx::default(),
            ink: None,
            tray_uploaded: Vec::new(),
            pos: None,
            tray_shown: tray_expanded,
            tray_seen: tray_expanded,
            motion: BarMotion::default(),
            limit: FrameLimit::default(),
            refresh_hz: 0,
        }
    }

    /// The item under a point of the window, if the pointer may act on it: while the row moves its icons, the "more"
    /// item and the media item that slides with it are out of reach ([`live`]).
    fn item_at(&self, x: i32, y: i32) -> Option<Item> {
        let moving = self.motion.running();
        self.frame
            .as_ref()?
            .item_at(x, y)
            .filter(|i| live(*i, moving))
    }
}

/// All top bars.
#[derive(Default)]
pub struct TopBars {
    states: HashMap<String, BarState>,
    /// The front app of every monitor as of the last [`TopBars::sync_fronts`]; a bar that is made again (hot-plug,
    /// `top_bar.enabled` toggled) shows its monitor's front app at once.
    fronts: HashMap<String, FrontView>,
    names: crate::apps::names::Names,
    /// The active tab's title of a front Arc or Dia window, read by a worker through UI Automation.
    tabs: crate::apps::tab_title::TabTitles,
    clock_text: String,
    /// What the volume, network, battery and tray items show.
    status: Status,
    /// The wheel's leftover over the volume item (a high-precision wheel sends parts of a notch).
    wheel: volume::Wheel,
    /// A wallpaper worker is running.
    sampling: bool,
    /// Another read was asked for while the worker ran.
    resample: bool,
    /// Failed reads tried again since the last change of the wallpaper (at most one).
    retries: u8,
    /// What the pointer did on the tray icons in the bars (hover, popup, double click).
    gestures: Gestures,
    /// The bar whose tray icon the pointer is on (for the anchor and the tip).
    tray_device: Option<String>,
    /// What the bars were last drawn with of the tray row ([`draw_key`]): a change of the list that leaves it alone draws nothing.
    tray_draw: Option<TrayDraw>,
    /// The number of the last click on a chevron ([`tray_write`]): a value of the file read while its write is not over
    /// that is not the one the click set is an older one.
    tray_seq: u64,
    /// The frame clock of the tray rows' motion, made with the first bar.
    motion_clock: Option<TrayClock>,
    /// "Animation effects" is off in Windows: the rows change at once.
    animations_off: bool,
    /// The cover box last given to the media model, in physical pixels (`None`: no cover wanted).
    cover_px: Option<u32>,
    /// Where the hover tip of the media item stands.
    media_tip: media_state::TipPhase,
    /// The wheel's leftover over the media item's volume slider.
    media_wheel: volume::Wheel,
    /// Whose audio sessions the volume watcher was last pointed at for the slider (`None`: it is not wanted).
    volume_target: Option<crate::media::volume::Target>,
}

#[cfg(test)]
mod tests;

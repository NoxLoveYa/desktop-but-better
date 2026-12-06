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

use std::collections::HashMap;
use std::path::Path;
use std::sync::Mutex;

use dbb_config::{ItemBackground, Settings};
use dbb_glass::{Alpha, Fill, RectF};
use dbb_win::tray::table::IconKey;
use dbb_win::{
    desktop_layer,
    glyph::{self, Glyph},
    text::{self, Shadow},
    wallpaper::{self, Sample},
};
use windows::Win32::{
    Foundation::{HWND, LPARAM, WPARAM},
    UI::WindowsAndMessaging::{KillTimer, PostMessageW, SetTimer, WM_TIMER},
};

use super::compose::{self, Area, Frame, Inputs, Item, Measure};
use super::input::{self, Button};
use super::menus::{self, Anchor, AppTarget};
use super::style::Ink;
use super::tray_row::{self, Dwell, Gestures, TrayRow, MAX_INLINE};
use super::{style, system, tip, tray_write};
use crate::appbar::Placed;
use crate::apps::{AppId, Hwnd, Model};
use crate::bar::window::BarWindow;
use crate::bar::{Piece, Rect};
use crate::clock::{self, Locale};
use crate::glass_window::{GlassWindow, Look, Paint, QuadSpec, TextSpec};
use crate::monitors::MonitorDesc;
use crate::msgs;
use crate::tray::{Delivery, IconView};
use crate::volume;

/// The time or the locale changed (`WM_TIMECHANGE`, `WM_SETTINGCHANGE` "intl"): the app posts it. Well above the
/// `msgs` block (1 to 8) and the dock's block (`dock::wm`, 0x40 to 0x46).
pub const WM_APP_CLOCK: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 0x60;
/// The clock's one-shot timer (timer ids: `msgs` 1 and 2, the dock 0x40).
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
pub const WALLPAPER_CHANGED: usize = 0;
pub const WALLPAPER_READ: usize = 1;
const WALLPAPER_RETRY_MS: u32 = 1500;

// Slots in the window's content model (`glass_window::content`): text labels, image and quads each have their own.
const TEXT_NAME: usize = 0;
const TEXT_TITLE: usize = 1;
const TEXT_CLOCK: usize = 2;
const TEXT_BATTERY: usize = 3;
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
}

/// The click table (`shell-design.md` 6.4): the Windows glyph left Start, right the dbb menu; app name the app menu;
/// clock our calendar popover (W12); bell the notification centre; the speaker the volume popover, the network glyph
/// the network popover, the battery the battery popover; the tray chevron shows or hides the tray icons (left) or opens
/// the tray popover (right), and so does the "more" item (M3). A click on a tray icon is the app's, not in this table.
fn action(button: Button, item: Item) -> Option<Action> {
    match (button, item) {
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
        }
    }
}

/// All top bars.
#[derive(Default)]
pub struct TopBars {
    states: HashMap<String, BarState>,
    /// The front app of every monitor as of the last [`TopBars::sync_fronts`]; a bar that is made again (hot-plug,
    /// `top_bar.enabled` toggled) shows its monitor's front app at once.
    fronts: HashMap<String, FrontView>,
    names: super::names::Names,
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
}

impl TopBars {
    pub fn new() -> Self {
        Self::default()
    }

    /// Reserves the strip on `monitor`, then puts the bar window in it and draws the content.
    pub fn layout(
        &mut self,
        bar: &mut BarWindow,
        monitor: &MonitorDesc,
        settings: &Settings,
    ) -> Placed {
        // Everything of the bar is laid out at the monitor's DPI times `top_bar.scale`.
        let dpi = crate::bar::ui_dpi(monitor.dpi, settings.top_bar.scale);
        // At a small `top_bar.scale` the text keeps its minimum size, so the strip grows to hold it.
        let thickness = super::strip_thickness(settings.top_bar.height_px, dpi)
            .max(super::compose::min_strip_h(dpi, &Gdi));
        let placed = crate::bar::reserve(bar, monitor.rect, thickness, true);
        let Placed::Strip { rect: strip, .. } = placed else {
            return placed;
        };

        // A bar that was made again has new windows: what the pointer was doing on its icons (a tip up, a pop-up open) is over.
        if self
            .states
            .get(&bar.device)
            .is_some_and(|s| s.input != 0 && s.input != bar.hwnds()[1])
        {
            self.tray_leave(&bar.device);
        }
        let st = self
            .states
            .entry(bar.device.clone())
            .or_insert_with(|| BarState::new(settings.top_bar.tray_expanded.get(&bar.device)));
        // A bar that was made again (monitor unplugged and back) has new windows: its old hover state means nothing.
        let input_hwnd = bar.hwnds()[1];
        if st.input != input_hwnd {
            st.input = input_hwnd;
            st.pointer = input::State::default();
            st.pos = None;
            st.glyphs = GlyphPx::default();
            st.tray_uploaded.clear();
        }
        st.geometry = Some(Geometry {
            window: strip,
            monitor: monitor.rect,
            strip_h: thickness,
            dpi,
        });
        self.clock_text = clock::now_text(&settings.clock, &Locale::user());
        present(
            st,
            bar,
            settings,
            &self.clock_text,
            self.fronts.get(&bar.device),
            &self.status,
        );
        arm_clock(settings);
        placed
    }

    /// A bar went away: forget it, and stop the clock timer with the last one.
    pub fn forget(&mut self, device: &str) {
        // Its icons are not under the pointer any more: a pop-up that was open is closed and a tip that was up goes.
        self.tray_leave(device);
        self.states.remove(device);
        if self.states.is_empty() {
            kill_timer(TIMER_CLOCK);
            kill_timer(TIMER_START);
            kill_timer(TIMER_WALLPAPER);
        }
    }

    /// Draws every laid-out bar again from its state: the look, the settings or the clock changed.
    pub fn refresh(&mut self, bars: &mut [BarWindow], settings: &Settings) {
        for bar in bars {
            if let Some(st) = self.states.get_mut(&bar.device) {
                present(
                    st,
                    bar,
                    settings,
                    &self.clock_text,
                    self.fronts.get(&bar.device),
                    &self.status,
                );
            }
        }
    }

    /// [`refresh`](Self::refresh) for the bars whose window is in `only` (a scheme that follows the backdrop changes
    /// per window: a cross-fade of one bar draws that bar only).
    pub fn refresh_of(&mut self, bars: &mut [BarWindow], settings: &Settings, only: &[isize]) {
        for bar in bars.iter_mut().filter(|b| only.contains(&b.hwnd())) {
            if let Some(st) = self.states.get_mut(&bar.device) {
                present(
                    st,
                    bar,
                    settings,
                    &self.clock_text,
                    self.fronts.get(&bar.device),
                    &self.status,
                );
            }
        }
    }

    /// `top_bar.*` or `clock.*` changed: new clock text and timer, then every bar again.
    pub fn on_settings(&mut self, bars: &mut [BarWindow], settings: &Settings) {
        self.clock_text = clock::now_text(&settings.clock, &Locale::user());
        arm_clock(settings);
        self.refresh(bars, settings);
    }

    /// The window model's front apps or titles changed (`Delta::front`), or bars were made: every monitor takes the
    /// front app of its own (`Model::front_on`), and the bars whose front app changed are drawn again.
    pub fn sync_fronts(
        &mut self,
        bars: &mut [BarWindow],
        settings: &Settings,
        model: &Model,
        monitors: &[MonitorDesc],
    ) {
        for m in monitors {
            match self.front_of(model, &m.device) {
                Some(front) => {
                    self.fronts.insert(m.device.clone(), front);
                }
                None => {
                    self.fronts.remove(&m.device);
                }
            }
        }
        crate::trace::step("top names");
        // The bars compare what they drew with what they would draw: unchanged ones cost a comparison.
        self.refresh(bars, settings);
        crate::trace::step("top draw");
    }

    /// The names worker resolved some app names ([`super::names::WM_APP_NAMES`]): `true` when the fronts are to be
    /// synced again ([`TopBars::sync_fronts`]) so the bars show them.
    pub fn take_names(&mut self) -> bool {
        self.names.take_ready()
    }

    fn front_of(&mut self, model: &Model, device: &str) -> Option<FrontView> {
        let f = model.front_on(device)?;
        let name = self.names.name(&f.app, f.hwnd);
        Some(FrontView {
            app: f.app,
            window: f.hwnd,
            name,
            title: f.title,
        })
    }

    /// One of [`owns_message`]'s messages.
    pub fn on_message(&mut self, msg: u32, wp: usize, bars: &mut [BarWindow], settings: &Settings) {
        match msg {
            WM_APP_CLOCK => self.on_clock(bars, settings),
            WM_TIMER if wp == TIMER_CLOCK => self.on_clock(bars, settings),
            WM_TIMER if wp == TIMER_START => {
                kill_timer(TIMER_START);
                system::finish_start();
            }
            WM_APP_WALLPAPER if wp == WALLPAPER_CHANGED => {
                self.retries = 0;
                self.request_wallpaper();
            }
            WM_APP_WALLPAPER => self.on_wallpaper_read(bars, settings),
            WM_TIMER if wp == TIMER_WALLPAPER => {
                kill_timer(TIMER_WALLPAPER);
                self.request_wallpaper();
            }
            WM_TIMER if wp == TIMER_TRAY_DWELL => {
                kill_timer(TIMER_TRAY_DWELL);
                self.on_tray_dwell();
            }
            _ => {}
        }
    }

    // --- the wallpaper behind the bars --------------------------------------------------------------------------

    /// The picture behind the bars may have changed (start, another picture, monitors, the size of a strip): a worker
    /// reads the wallpaper under every strip and posts [`WM_APP_WALLPAPER`]. One worker at a time; a request that
    /// comes while it runs makes it run again when it is done.
    pub fn request_wallpaper(&mut self) {
        if self.sampling {
            self.resample = true;
            return;
        }
        let jobs: Vec<(String, Rect, i32)> = self
            .states
            .iter()
            .filter_map(|(d, s)| s.geometry.map(|g| (d.clone(), g.monitor, g.strip_h)))
            .collect();
        if jobs.is_empty() {
            return;
        }
        self.sampling = true;
        let spawned = std::thread::Builder::new()
            .name("wallpaper".into())
            .spawn(move || {
                let reads: Vec<WallpaperRead> = jobs
                    .into_iter()
                    .map(|(device, monitor, strip_h)| {
                        // The file read is cheap for a placeholder and tells `layer_luma` which file is reported.
                        let reading = select(wallpaper::sample(monitor, strip_h), |file| {
                            desktop_layer::layer_luma(monitor, strip_h, file)
                        });
                        WallpaperRead {
                            reading,
                            device,
                            monitor,
                            strip_h,
                        }
                    })
                    .collect();
                if let Ok(mut slot) = WALLPAPER_RESULT.lock() {
                    *slot = reads;
                }
                post_to_app(WM_APP_WALLPAPER, WALLPAPER_READ);
            });
        if let Err(e) = spawned {
            self.sampling = false;
            log::warn!("wallpaper worker: {e}; the bars follow the Windows theme");
        }
    }

    /// The worker finished: every bar whose layout still is the one that was read takes its ink (hysteresis against
    /// the ink in use); a wallpaper that could not be read leaves the Windows theme in charge.
    fn on_wallpaper_read(&mut self, bars: &mut [BarWindow], settings: &Settings) {
        self.sampling = false;
        let reads = WALLPAPER_RESULT
            .lock()
            .map(|mut r| std::mem::take(&mut *r))
            .unwrap_or_default();
        let mut failed = false;
        for r in reads {
            let Some(st) = self.states.get_mut(&r.device) else {
                continue;
            };
            if st
                .geometry
                .is_none_or(|g| g.monitor != r.monitor || g.strip_h != r.strip_h)
            {
                // The bar moved or changed size while the worker read: read again.
                self.resample = true;
                continue;
            }
            let ink = r.reading.luma().map(|l| style::choose(l, st.ink));
            match &r.reading {
                Reading::Layer { luma, file } => log::info!(
                    "top bar on {}: desktop layer (reported file {}), luma {luma:.3} under the strip, text {ink:?}",
                    r.device,
                    file.as_deref().unwrap_or("none")
                ),
                Reading::File(Sample::Picture { luma, path, position }) => log::info!(
                    "top bar on {}: file {} ({position:?}), luma {luma:.3} under the strip, text {ink:?}",
                    r.device,
                    path.file_name().map(|n| n.to_string_lossy()).unwrap_or_default()
                ),
                Reading::File(Sample::Colour { luma }) => {
                    log::info!("top bar on {}: solid colour wallpaper, luma {luma:.3}, text {ink:?}", r.device)
                }
                Reading::File(Sample::Unavailable(why)) => {
                    failed = true;
                    log::info!("top bar on {}: wallpaper not readable ({why}); text follows the Windows theme", r.device);
                }
            }
            st.ink = ink;
        }
        if failed && self.retries == 0 {
            self.retries = 1;
            set_timer(TIMER_WALLPAPER, WALLPAPER_RETRY_MS);
        }
        if std::mem::take(&mut self.resample) {
            self.request_wallpaper();
        }
        self.refresh(bars, settings);
    }

    /// The minute (or second) turned, or the system time or locale changed: new text, redraw only if it differs, and the
    /// next one-shot timer.
    fn on_clock(&mut self, bars: &mut [BarWindow], settings: &Settings) {
        let text = clock::now_text(&settings.clock, &Locale::user());
        if text != self.clock_text {
            self.clock_text = text;
            self.refresh(bars, settings);
        }
        arm_clock(settings);
    }

    /// A mouse message of an input window, as the window forwards it (`window`: the low 32 bits of its handle, `msg`
    /// the mouse message, `lparam` its position). Returns `false` when the window is not a top bar's, so the caller
    /// can offer it to the dock.
    pub fn on_mouse(
        &mut self,
        window: u32,
        msg: u32,
        lparam: isize,
        bars: &mut [BarWindow],
        settings: &Settings,
    ) -> bool {
        let Some((device, st)) = self
            .states
            .iter_mut()
            .find(|(_, s)| s.input as usize as u32 == window)
        else {
            return false;
        };
        let Some(event) = input::decode(msg, lparam) else {
            return true;
        };
        match event {
            input::Pointer::Move(x, y)
            | input::Pointer::Down(_, x, y)
            | input::Pointer::Up(_, x, y) => st.pos = Some((x, y)),
            input::Pointer::Leave => st.pos = None,
            input::Pointer::Wheel(_) => {}
        }
        let Some(frame) = st.frame.as_ref() else {
            return true;
        };
        let before = st.pointer.hover;
        let outcome = st.pointer.apply(event, |x, y| frame.item_at(x, y));
        let after = st.pointer.hover;
        if after != Some(Item::Volume) {
            // A notch is not added up across two visits of the item.
            self.wheel.reset();
        }
        let device = device.clone();
        if before != after
            && (matches!(before, Some(Item::TrayIcon(_)))
                || matches!(after, Some(Item::TrayIcon(_))))
        {
            self.tray_hover(&device, after);
        }
        if outcome.redraw {
            if let (Some(bar), Some(st)) = (
                bars.iter_mut().find(|b| b.device == device),
                self.states.get_mut(&device),
            ) {
                present(
                    st,
                    bar,
                    settings,
                    &self.clock_text,
                    self.fronts.get(&device),
                    &self.status,
                );
            }
        }
        if let Some((Item::Volume, delta)) = outcome.wheel {
            self.wheel_volume(delta, bars, settings);
        }
        if let Some((button, item)) = outcome.click {
            match (item, action(button, item)) {
                (Item::TrayIcon(n), _) => self.tray_click(&device, button, usize::from(n)),
                (_, Some(Action::TrayToggle)) => self.toggle_tray(&device, bars, settings),
                (_, Some(a)) => self.run(a, &device, item),
                (_, None) => {}
            }
        }
        true
    }

    // --- the tray icons in the bar ------------------------------------------------------------------------------------

    /// The screen rectangle of an item's plate on bar `device`, with that bar's monitor.
    fn plate_on_screen(&self, device: &str, item: Item) -> Option<(Rect, Rect)> {
        let st = self.states.get(device)?;
        let (g, area) = (st.geometry?, st.frame.as_ref()?.area(item)?);
        let rect = Rect {
            left: g.window.left + area.left,
            top: g.window.top + area.top,
            right: g.window.left + area.right,
            bottom: g.window.top + area.bottom,
        };
        Some((rect, g.monitor))
    }

    /// Posts `events` to tray icon `i` of the list, with the icon's place in the bar as the anchor (`(0, 0)` when the icon is
    /// not drawn any more: only a `NIN_POPUPCLOSE` can come to one). Returns `true` when something was posted.
    fn tray_send(&self, device: &str, i: usize, events: Vec<u32>) -> bool {
        let Some(v) = self.status.tray.as_ref().and_then(|t| t.icons.get(i)) else {
            return false;
        };
        let anchor = self
            .plate_on_screen(device, Item::TrayIcon(i as u16))
            .map_or((0, 0), |(r, _)| tray_row::anchor_of(r));
        let d = Delivery {
            hwnd: v.hwnd,
            pid: v.pid,
            callback_msg: v.callback_msg,
            uid: v.uid,
            version: v.version,
            events,
            anchor,
        };
        crate::tray::deliver(&d) > 0
    }

    /// The pointer moved onto tray icon `to` of bar `device`, or off the icons (`to` is any other item or none): the icon is
    /// told (`WM_MOUSEMOVE`, `NIN_POPUPCLOSE`), its tip waits for the dwell, and a tip that is up goes.
    fn tray_hover(&mut self, device: &str, to: Option<Item>) {
        let Some(view) = self.status.tray.as_ref() else {
            return;
        };
        let on = match to {
            Some(Item::TrayIcon(n)) => Some(usize::from(n)),
            _ => None,
        };
        // The same icon again (the bars were drawn again under a pointer that did not move): its tip stays.
        if self.gestures.is_on(&view.icons, on) {
            return;
        }
        let hover = self.gestures.hover_to(&view.icons, on);
        tip::hide(HWND(msgs::app_hwnd() as *mut _));
        for (i, events) in hover.send {
            self.tray_send(device, i, events);
        }
        self.tray_device = on.map(|_| device.to_string());
        if hover.dwell {
            set_timer(TIMER_TRAY_DWELL, crate::popover::tray::HOVER_DWELL_MS);
        } else {
            kill_timer(TIMER_TRAY_DWELL);
        }
    }

    /// The pointer rested on its tray icon: a version 4 icon that draws its own pop-up is sent `NIN_POPUPOPEN`; any other with a
    /// tip gets the tip in a label under it.
    fn on_tray_dwell(&mut self) {
        let (Some(view), Some(device)) = (self.status.tray.as_ref(), self.tray_device.clone())
        else {
            return;
        };
        match self.gestures.dwell(&view.icons) {
            Dwell::None => {}
            Dwell::Popup(i, events) => {
                self.tray_send(&device, i, events);
            }
            Dwell::Tip(i) => {
                let Some(((plate, monitor), v)) = self
                    .plate_on_screen(&device, Item::TrayIcon(i as u16))
                    .zip(view.icons.get(i))
                else {
                    return;
                };
                let dpi = self
                    .states
                    .get(&device)
                    .and_then(|s| s.geometry)
                    .map_or(96, |g| g.dpi);
                let (cx, y) = tray_row::anchor_of(plate);
                let text = crate::popover::tray::tip_line(&v.tip);
                tip::show(
                    HWND(msgs::app_hwnd() as *mut _),
                    &text,
                    cx,
                    y + crate::bar::scale(TIP_GAP, dpi),
                    monitor.left,
                    monitor.right,
                    dpi,
                );
            }
        }
    }

    /// A click on tray icon `n` of bar `device`: the app is told, synchronously in this turn (it is allowed to take the
    /// foreground first, `tray::deliver`), and the tip goes.
    fn tray_click(&mut self, device: &str, button: Button, n: usize) {
        tip::hide(HWND(msgs::app_hwnd() as *mut _));
        kill_timer(TIMER_TRAY_DWELL);
        let Some(view) = self.status.tray.as_ref() else {
            return;
        };
        let (now, double) = (tick_ms(), double_click_ms());
        let Some(events) = self
            .gestures
            .click(&view.icons, n, button == Button::Left, now, double)
        else {
            return;
        };
        self.tray_send(device, n, events);
    }

    /// A click on the chevron of bar `device`: its icons are shown or hidden, on that monitor only. The state is drawn at
    /// once (that bar alone) and written to the settings file (`top_bar.tray_expanded` of the monitor; the settings watch
    /// applies it again, which changes nothing).
    fn toggle_tray(&mut self, device: &str, bars: &mut [BarWindow], settings: &Settings) {
        if self.status.tray.is_none() {
            return;
        }
        let Some(st) = self.states.get_mut(device) else {
            return;
        };
        st.tray_shown = !st.tray_shown;
        let expanded = st.tray_shown;
        // The icons of this bar are going or coming: whatever the pointer was on there is forgotten (an open pop-up is closed).
        self.tray_leave(device);
        tip::hide(HWND(msgs::app_hwnd() as *mut _));
        kill_timer(TIMER_TRAY_DWELL);
        // The write is a worker's (the UI thread never waits for the disk); clicks that come while it writes are coalesced.
        self.tray_seq += 1;
        tray_write::queue(device, expanded, self.tray_seq);
        self.refresh_of_devices(bars, settings, &[device.to_string()]);
        self.tray_draw = self.current_draw_key();
        self.rehover(bars, settings);
    }

    /// Draws the bars of `devices` again from their state.
    fn refresh_of_devices(
        &mut self,
        bars: &mut [BarWindow],
        settings: &Settings,
        devices: &[String],
    ) {
        for bar in bars.iter_mut().filter(|b| devices.contains(&b.device)) {
            if let Some(st) = self.states.get_mut(&bar.device) {
                present(
                    st,
                    bar,
                    settings,
                    &self.clock_text,
                    self.fronts.get(&bar.device),
                    &self.status,
                );
            }
        }
    }

    /// The number of tray icons the widest bar draws now (the icons past it are in the popover): what [`draw_key`] counts as
    /// visible. Before any bar was laid out: all that a bar could hold.
    fn drawn_icons(&self) -> usize {
        self.states
            .values()
            .filter_map(|s| s.frame.as_ref())
            .map(|f| f.tray_icons.len())
            .max()
            .unwrap_or(MAX_INLINE)
    }

    fn current_draw_key(&self) -> Option<TrayDraw> {
        draw_key(
            self.status.tray.as_ref(),
            self.drawn_icons(),
            self.states.values().any(|s| s.tray_shown),
        )
    }

    /// Takes the latest tray row (the gestures and the tips read it) and says whether the bars must be drawn again: only a
    /// change of [`draw_key`] does. The key is kept as the one last drawn.
    fn take_tray(&mut self, view: Option<TrayView>) -> bool {
        self.status.tray = view;
        let key = self.current_draw_key();
        key != std::mem::replace(&mut self.tray_draw, key.clone())
    }

    /// What the pointer was doing on the icons of bar `device` is over (the bar went away or was made again): a pop-up that an
    /// icon was told to open is closed, a tip that is up goes, the dwell is cancelled.
    fn tray_leave(&mut self, device: &str) {
        if self.tray_device.as_deref() != Some(device) {
            return;
        }
        if let Some(view) = self.status.tray.as_ref() {
            for (i, events) in self.gestures.leave(&view.icons).send {
                self.tray_send(device, i, events);
            }
        }
        tip::hide(HWND(msgs::app_hwnd() as *mut _));
        kill_timer(TIMER_TRAY_DWELL);
        self.tray_device = None;
    }

    /// The bars were laid out again (an icon came or went, the row opened or closed): what is under each pointer is looked up
    /// in the new frame, as the pointer has not moved, and an icon that is now there gets its `WM_MOUSEMOVE` (the first icon
    /// leaving shifts the slots: the same slot may hold another icon). The bars whose hover changed are drawn again.
    fn rehover(&mut self, bars: &mut [BarWindow], settings: &Settings) {
        let devices: Vec<String> = self.states.keys().cloned().collect();
        for device in devices {
            let Some(st) = self.states.get_mut(&device) else {
                continue;
            };
            let (Some((x, y)), Some(frame)) = (st.pos, st.frame.as_ref()) else {
                continue;
            };
            let (now, was) = (frame.item_at(x, y), st.pointer.hover);
            st.pointer.hover = now;
            if matches!(now, Some(Item::TrayIcon(_))) || matches!(was, Some(Item::TrayIcon(_))) {
                self.tray_hover(&device, now);
            }
            if now != was {
                if let (Some(bar), Some(st)) = (
                    bars.iter_mut().find(|b| b.device == device),
                    self.states.get_mut(&device),
                ) {
                    present(
                        st,
                        bar,
                        settings,
                        &self.clock_text,
                        self.fronts.get(&device),
                        &self.status,
                    );
                }
            }
        }
    }

    /// The wheel turned over the volume item: whole notches move the volume by [`volume::WHEEL_STEP_PERCENT`] each. The
    /// new value is set at once (`dbb_win::audio::set_volume` keeps it for the next notch) and drawn from there.
    fn wheel_volume(&mut self, delta: i32, bars: &mut [BarWindow], settings: &Settings) {
        let notches = self.wheel.push(delta);
        let state = dbb_win::audio::state();
        if notches == 0 || !state.available {
            return;
        }
        let target = volume::stepped(state.percent(), notches);
        if target != state.percent() || state.muted {
            dbb_win::audio::set_volume(target as f32 / 100.0);
            self.on_audio(bars, settings);
        }
    }

    /// The volume, the mute or the devices changed (or the setting did): the speaker is chosen again, and the bars are
    /// drawn again only when it differs from the one shown.
    pub fn on_audio(&mut self, bars: &mut [BarWindow], settings: &Settings) {
        let state = dbb_win::audio::state();
        let view = (settings.top_bar.volume && state.available)
            .then(|| volume::glyph_for(state.percent(), state.muted));
        if view != self.status.volume {
            self.status.volume = view;
            self.refresh(bars, settings);
        }
    }

    /// The connection or the Wi-Fi signal changed (or the setting did): the glyph is chosen again, and the bars are drawn
    /// again only when it differs from the one shown.
    pub fn on_network(&mut self, bars: &mut [BarWindow], settings: &Settings) {
        let view = if settings.top_bar.network {
            crate::network::glyph_for(&dbb_win::network::state())
        } else {
            None
        };
        if view != self.status.network {
            self.status.network = view;
            self.refresh(bars, settings);
        }
    }

    /// The battery level, the power source, the energy saver or the power mode changed (or the setting did): the item is
    /// chosen again, and the bars are drawn again only when the glyph or the percentage differs from the one shown.
    pub fn on_battery(&mut self, bars: &mut [BarWindow], settings: &Settings) {
        let view = if settings.top_bar.battery {
            crate::battery::item_for(&dbb_win::power::status())
        } else {
            None
        };
        if view != self.status.battery {
            self.status.battery = view;
            self.refresh(bars, settings);
        }
    }

    /// A tray icon appeared, went away or changed, or `top_bar.tray` or `top_bar.tray_expanded` did: the chevron is shown
    /// while the host is on and at least one icon is visible (with the icons after it on the monitors whose bar shows them),
    /// and the bars are drawn again only when that differs from what they show. A change of one monitor's state draws that
    /// monitor's bar only.
    pub fn on_tray(&mut self, bars: &mut [BarWindow], settings: &Settings) {
        let stale = tray_write::pending(self.tray_seq);
        let mut flipped: Vec<String> = Vec::new();
        for (device, st) in self.states.iter_mut() {
            let shown = follow_setting(
                settings.top_bar.tray_expanded.get(device),
                &mut st.tray_seen,
                st.tray_shown,
                stale,
            );
            if shown != std::mem::replace(&mut st.tray_shown, shown) {
                flipped.push(device.clone());
            }
        }
        let view = if settings.top_bar.tray {
            let icons = crate::tray::snapshot();
            (!icons.is_empty()).then_some(TrayView { icons })
        } else {
            None
        };
        let list_changed = view != self.status.tray;
        if !list_changed && flipped.is_empty() {
            return;
        }
        // The icons the pointer was on may be gone: what it had open is closed first, against the old list.
        if let (true, Some(old), Some(device)) = (
            list_changed,
            self.status.tray.as_ref(),
            self.tray_device.clone(),
        ) {
            let still = view.as_ref().map(|v| v.icons.as_slice());
            if still.is_none_or(|s| self.gestures.hovered(s).is_none()) {
                let hover = self.gestures.leave(&old.icons);
                for (i, events) in hover.send {
                    self.tray_send(&device, i, events);
                }
                tip::hide(HWND(msgs::app_hwnd() as *mut _));
            }
        }
        // The latest list is kept for the gestures and the tips; the bars are drawn again only when what they show changed.
        let draw_all = list_changed && self.take_tray(view);
        if draw_all {
            self.refresh(bars, settings);
        } else if !flipped.is_empty() {
            self.refresh_of_devices(bars, settings, &flipped);
            self.tray_draw = self.current_draw_key();
        }
        if draw_all || !flipped.is_empty() {
            self.rehover(bars, settings);
        }
    }

    fn run(&mut self, a: Action, device: &str, item: Item) {
        let owner = msgs::app_hwnd();
        match a {
            Action::Start => open_start(None),
            Action::Notifications => {
                system::open_notification_centre();
            }
            // Writes the settings and draws the bars: `on_mouse` does it, it has what that needs.
            Action::TrayToggle => {}
            Action::DbbMenu
            | Action::AppMenu
            | Action::Calendar
            | Action::VolumePopover
            | Action::NetworkPopover
            | Action::BatteryPopover
            | Action::TrayPopover => {
                let Some(st) = self.states.get(device) else {
                    return;
                };
                let (Some(g), Some(area)) =
                    (st.geometry, st.frame.as_ref().and_then(|f| f.area(item)))
                else {
                    return;
                };
                let anchor = Anchor {
                    rect: Rect {
                        left: g.window.left + area.left,
                        top: g.window.top + area.top,
                        right: g.window.left + area.right,
                        bottom: g.window.top + area.bottom,
                    },
                    device: device.to_string(),
                    dpi: g.dpi,
                };
                match (a, self.fronts.get(device)) {
                    (Action::DbbMenu, _) => menus::open_dbb_menu(anchor, owner),
                    (Action::Calendar, _) => menus::open_calendar(anchor),
                    (Action::VolumePopover, _) => menus::open_volume(anchor),
                    (Action::NetworkPopover, _) => menus::open_network(anchor),
                    (Action::BatteryPopover, _) => menus::open_battery(anchor),
                    (Action::TrayPopover, _) => menus::open_tray(anchor),
                    (_, Some(f)) => menus::open_app_menu(
                        anchor,
                        AppTarget {
                            app: f.app.clone(),
                            window: f.window,
                            name: f.name.clone(),
                        },
                        owner,
                    ),
                    _ => {}
                }
            }
        }
    }
}

/// Whether the tray icons are shown on one monitor: the settings file's value for it when it differs from the one seen last
/// (`seen`: an edit of the file, or the chevron's own write read back), else `current`, which the chevron may have flipped
/// before the file was read back. `stale`: the last click's write is not over, so a value that is not the one the click set
/// is an echo of an older write (a double click: the first write read back after the second click) and is left alone.
fn follow_setting(setting: bool, seen: &mut bool, current: bool, stale: bool) -> bool {
    if setting == *seen || (stale && setting != current) {
        return current;
    }
    *seen = setting;
    setting
}

// --- drawing ----------------------------------------------------------------------------------------------------------

/// Lays the bar out from its state (when something it depends on changed), draws the content into the window and places
/// the window with the mouse areas of the items.
fn present(
    st: &mut BarState,
    bar: &mut BarWindow,
    settings: &Settings,
    clock_text: &str,
    front: Option<&FrontView>,
    status: &Status,
) {
    let Some(g) = st.geometry else { return };
    let (name, title) = compose::left_text(
        front.map(|f| f.name.as_str()),
        front.map(|f| f.title.as_str()),
        settings.top_bar.window_title,
    );
    let inputs = Inputs {
        window_w: g.window.width(),
        strip_h: g.strip_h,
        dpi: g.dpi,
        name,
        title,
        clock: clock_text.to_string(),
        bell: settings.top_bar.notification_icon,
        volume: status.volume,
        network: status.network,
        battery: status.battery.clone(),
        tray: status.tray.as_ref().map(|t| TrayRow {
            expanded: st.tray_shown,
            icons: t.icons.len(),
        }),
    };
    if st.key.as_ref() != Some(&inputs) {
        st.frame = Some(compose::compose(&inputs, &Gdi));
        st.key = Some(inputs);
    }
    let Some(frame) = st.frame.as_ref() else {
        return;
    };
    let look = *bar.glass().look();
    let pct = settings.top_bar.background_opacity;
    let background = compose::background_shown(settings.top_bar.background, pct);
    let plated = settings.top_bar.item_background;
    let ink = |item: Item| ink_of(item, &look, st.ink, background, &plated, pct);
    let tray = TrayPaint {
        icons: status.tray.as_ref().map_or(&[][..], |t| t.icons.as_slice()),
        uploaded: &mut st.tray_uploaded,
    };
    paint(
        bar.glass(),
        frame,
        &mut st.glyphs,
        st.pointer,
        &look,
        &ink,
        tray,
    );
    let line = background.then(|| {
        (
            compose::strip_line(g.window.width(), g.strip_h),
            style::resolve(&look, st.ink, true),
        )
    });
    strip_line(bar.glass(), line, &look);
    let areas: Vec<Rect> = frame.areas.iter().map(|a| a.rect).collect();
    let piece = compose::background(background, g.window.width(), g.strip_h);
    // No plates at 0 % opacity, like the strip: nothing to see, but a sprite (and in refraction a source) to pay for.
    let plates_on = plated.any() && pct > 0;
    let plates: Vec<Piece> = if plates_on {
        compose::plates(frame, &plated, g.strip_h, g.dpi)
            .into_iter()
            .map(|(_, p)| p)
            .collect()
    } else {
        Vec::new()
    };
    // A toggle is on, so a plate may come back at any moment (the app plate when a window is in front): the refraction
    // source stays and its region is sized for a plate, so a plate that comes and goes neither stops it nor resizes it.
    let reserve = plates_on.then(|| compose::plate_reserve(g.strip_h, g.dpi));
    bar.glass().keep_glass(reserve.map(|p| {
        (
            [p.rect.width() as f32, p.rect.height() as f32],
            p.radius as f32,
        )
    }));
    if let Err(e) = bar.place_flat(g.window, piece, &plates, &areas) {
        log::warn!("top bar on {}: {e}", bar.device);
    }
}

/// The colour family of one element's text and glyphs: the glass scheme when glass sits behind it (the whole bar's
/// strip, or its own plate) and is opaque enough (`style::resolve`), the wallpaper's ink otherwise.
fn ink_of(
    item: Item,
    look: &Look,
    sampled: Option<Ink>,
    background: bool,
    plated: &ItemBackground,
    pct: u32,
) -> Ink {
    let plate = compose::background_shown(compose::has_plate(plated, item), pct);
    style::resolve(look, sampled, background || plate)
}

/// The bottom outline of the full-width strip (quad `QUAD_STRIP_LINE`): a hairline in the family opposite to the glass,
/// above the glass and below the content. `None`: no strip, no line. The glass has no edge of its own (it is a flat
/// piece), so this is the one outline the strip has.
fn strip_line(glass: &mut GlassWindow, line: Option<(Rect, Ink)>, look: &Look) {
    match line {
        Some((r, ink)) => {
            // The theme's text colour in high contrast (read only then).
            let hc_text = if matches!(look.paint, Paint::HighContrast(_)) {
                let [r, g, b, _] = crate::menu::style::system_hc().text;
                [r, g, b]
            } else {
                [0.0; 3]
            };
            glass.set_quad(
                QUAD_STRIP_LINE,
                QuadSpec {
                    z: Z_PLATE - 1,
                    rect: rect_f(r),
                    radius: 0.0,
                    fill: Fill::Solid(style::strip_line_rgba(look, ink, hc_text)),
                    image: None,
                    opacity: 1.0,
                },
            )
        }
        None => glass.clear_quad(QUAD_STRIP_LINE),
    }
}

fn rect_f(r: Rect) -> RectF {
    RectF {
        x: r.left as f32,
        y: r.top as f32,
        w: r.width() as f32,
        h: r.height() as f32,
    }
}

/// A glyph of the bar: its image in `image` (rasterised again only when `px` changed) and a quad that tints it, with
/// the one-pixel shadow quad under it. `None` for `rect`: the glyph is gone.
#[allow(clippy::too_many_arguments)]
fn glyph_quads(
    glass: &mut GlassWindow,
    which: Glyph,
    rect: Option<Rect>,
    (image, quad, shadow_quad): (usize, usize, usize),
    px_in_use: &mut u32,
    colour: [f32; 4],
    shadow: [f32; 4],
) {
    let Some(r) = rect else {
        glass.clear_quad(quad);
        glass.clear_quad(shadow_quad);
        glass.clear_image(image);
        *px_in_use = 0;
        return;
    };
    let px = r.width().max(1) as u32;
    if *px_in_use != px {
        match glyph::rasterize(which, px) {
            Some(img) => {
                match glass.set_image(image, &img.rgba, img.size[0], img.size[1], Alpha::Straight) {
                    Ok(()) => *px_in_use = px,
                    Err(e) => log::warn!("top bar glyph {which:?}: {e}"),
                }
            }
            None => log::warn!("top bar glyph {which:?}: none at {px} px"),
        }
    }
    let quad_at = |z: i32, rect: RectF, fill: [f32; 4]| QuadSpec {
        z,
        rect,
        radius: 0.0,
        fill: Fill::Solid(fill),
        image: Some(image),
        opacity: 1.0,
    };
    let at = rect_f(r);
    glass.set_quad(
        shadow_quad,
        quad_at(
            Z_CONTENT - 1,
            RectF {
                y: at.y + 1.0,
                ..at
            },
            shadow,
        ),
    );
    glass.set_quad(quad, quad_at(Z_CONTENT, at, colour));
}

/// What `paint` needs of the tray icons: the list the frame's icon boxes are of, and the hash of the picture each of the
/// window's image slots holds.
struct TrayPaint<'a> {
    icons: &'a [IconView],
    uploaded: &'a mut Vec<u64>,
}

/// Puts the tray icons' pictures in their quads (an icon without a picture is a dim disc) and takes the quads and images of
/// the icons that are not drawn any more away. A picture is uploaded again only when its hash changed.
fn tray_icon_quads(glass: &mut GlassWindow, frame: &Frame, tray: TrayPaint<'_>, colour: [f32; 4]) {
    let TrayPaint { icons, uploaded } = tray;
    uploaded.resize(MAX_INLINE, 0);
    for (n, held) in uploaded.iter_mut().enumerate() {
        let (image, quad) = (IMAGE_TRAY_ICON + n, QUAD_TRAY_ICON + n);
        let Some(rect) = frame.tray_icons.get(n).copied() else {
            glass.clear_quad(quad);
            if *held != 0 {
                glass.clear_image(image);
                *held = 0;
            }
            continue;
        };
        match icons.get(n).and_then(|v| v.image.as_ref()) {
            Some(img) => {
                if *held != img.hash {
                    match glass.set_image(image, &img.rgba, img.w, img.h, Alpha::Straight) {
                        Ok(()) => *held = img.hash,
                        Err(e) => log::warn!("top bar tray icon {n}: {e}"),
                    }
                }
                // White fill: the picture's own colours (the quad's fill tints the texel).
                let spec = QuadSpec {
                    z: Z_CONTENT,
                    rect: rect_f(rect),
                    radius: 0.0,
                    fill: Fill::Solid([1.0; 4]),
                    image: Some(image),
                    opacity: 1.0,
                };
                glass.set_quad(quad, spec);
            }
            None => {
                let fill = [colour[0], colour[1], colour[2], 0.35];
                let spec = QuadSpec {
                    z: Z_CONTENT,
                    rect: rect_f(rect),
                    radius: rect.width() as f32 / 2.0,
                    fill: Fill::Solid(fill),
                    image: None,
                    opacity: 1.0,
                };
                glass.set_quad(quad, spec);
            }
        }
    }
}

/// The hover plate of an item: a pill the height of the plate, stronger while pressed.
fn plate_quad(rect: Rect, pressed: bool, ink: Ink) -> QuadSpec {
    QuadSpec {
        z: Z_PLATE,
        rect: rect_f(rect),
        radius: rect.height() as f32 / 2.0,
        fill: Fill::Solid(style::plate_rgba(ink, pressed)),
        image: None,
        opacity: 1.0,
    }
}

/// Puts the content of `frame` into the window's model: text, hover plates, the glyphs, each in the colours of its
/// element's ink (`ink_of`: the glass behind an element can decide its colour while the wallpaper decides the others').
/// Labels are rasterised again only when their text or style changed.
fn paint(
    glass: &mut GlassWindow,
    frame: &Frame,
    glyphs: &mut GlyphPx,
    pointer: input::State,
    look: &Look,
    ink_of: &dyn Fn(Item) -> Ink,
    tray: TrayPaint<'_>,
) {
    // Text colour and its soft shadow (straight RGBA) of one element.
    let colours = |item: Item| {
        let ink = ink_of(item);
        let rgb = style::text_rgb(ink);
        ([rgb[0], rgb[1], rgb[2], 1.0], style::shadow_rgba(look, ink))
    };
    let labels = [
        (TEXT_NAME, &frame.name, Item::AppName),
        (TEXT_TITLE, &frame.title, Item::AppName),
        (TEXT_CLOCK, &frame.clock, Item::Clock),
        (TEXT_BATTERY, &frame.battery_text, Item::Battery),
    ];
    for (slot, label, item) in labels {
        let Some(l) = label else {
            glass.clear_text(slot);
            continue;
        };
        let (colour, shadow) = colours(item);
        // No shadow in high contrast: the style without one is cheaper and sharper.
        let shadowed = shadow[3] > 0.0;
        let spec = TextSpec {
            text: &l.text,
            style: if shadowed {
                l.style.with_shadow(TEXT_SHADOW)
            } else {
                l.style
            },
            origin: l.origin,
            colour,
            z: Z_CONTENT,
            opacity: l.opacity,
            shadow_colour: shadow,
        };
        if let Err(e) = glass.set_text(slot, &spec) {
            log::debug!("top bar text {slot} ({:?}): {e}", l.text);
            glass.clear_text(slot);
        }
    }

    let pressed = pointer.pressed_item();
    for (slot, item) in ITEMS.into_iter().enumerate() {
        let lit = pointer.hover == Some(item) || pressed == Some(item);
        match frame.areas.iter().find(|a: &&Area| a.item == item) {
            Some(a) if lit => glass.set_quad(
                slot,
                plate_quad(a.rect, pressed == Some(item), ink_of(item)),
            ),
            _ => glass.clear_quad(slot),
        }
    }
    // The plates of the tray icons and of the "more" item: they come and go with the row.
    let plate_of = |item: Item| frame.areas.iter().find(|a: &&Area| a.item == item);
    let more = Item::TrayMore;
    match plate_of(more) {
        Some(a) if pointer.hover == Some(more) || pressed == Some(more) => glass.set_quad(
            QUAD_MORE_PLATE,
            plate_quad(a.rect, pressed == Some(more), ink_of(more)),
        ),
        _ => glass.clear_quad(QUAD_MORE_PLATE),
    }
    for n in 0..MAX_INLINE {
        let item = Item::TrayIcon(n as u16);
        match plate_of(item) {
            Some(a) if pointer.hover == Some(item) || pressed == Some(item) => glass.set_quad(
                QUAD_TRAY_PLATE + n,
                plate_quad(a.rect, pressed == Some(item), ink_of(item)),
            ),
            _ => glass.clear_quad(QUAD_TRAY_PLATE + n),
        }
    }

    // The glyph shadow is a copy one pixel down, at the strength of the text's.
    let glyph_colours = |item: Item| {
        let (colour, shadow) = colours(item);
        (colour, [shadow[0], shadow[1], shadow[2], shadow[3] * 0.6])
    };
    let (colour, glyph_shadow) = glyph_colours(Item::Logo);
    glyph_quads(
        glass,
        Glyph::Windows,
        Some(frame.logo),
        (IMAGE_LOGO, QUAD_LOGO, QUAD_LOGO_SHADOW),
        &mut glyphs.logo,
        colour,
        glyph_shadow,
    );
    let (colour, glyph_shadow) = glyph_colours(Item::Bell);
    glyph_quads(
        glass,
        Glyph::Bell,
        frame.bell,
        (IMAGE_BELL, QUAD_BELL, QUAD_BELL_SHADOW),
        &mut glyphs.bell,
        colour,
        glyph_shadow,
    );
    let (colour, glyph_shadow) = glyph_colours(Item::Volume);
    // The speaker has a drawing per level: another one is rasterised again even at the same size.
    let speaker = frame.volume.map(|(_, g)| g);
    if glyphs.volume_glyph != speaker {
        glyphs.volume = 0;
        glyphs.volume_glyph = speaker;
    }
    let (which, rect) = frame
        .volume
        .map_or((Glyph::Speaker0, None), |(rect, g)| (g, Some(rect)));
    glyph_quads(
        glass,
        which,
        rect,
        (IMAGE_VOLUME, QUAD_VOLUME, QUAD_VOLUME_SHADOW),
        &mut glyphs.volume,
        colour,
        glyph_shadow,
    );
    // The network glyph changes with the connection and the signal, as the speaker does with the level.
    let (colour, glyph_shadow) = glyph_colours(Item::Network);
    let connection = frame.network.map(|(_, g)| g);
    if glyphs.network_glyph != connection {
        glyphs.network = 0;
        glyphs.network_glyph = connection;
    }
    let (which, rect) = frame
        .network
        .map_or((Glyph::NetworkOff, None), |(rect, g)| (g, Some(rect)));
    glyph_quads(
        glass,
        which,
        rect,
        (IMAGE_NETWORK, QUAD_NETWORK, QUAD_NETWORK_SHADOW),
        &mut glyphs.network,
        colour,
        glyph_shadow,
    );
    // The battery has a drawing per level, charging state and alert: another one is rasterised again at the same size.
    let (colour, glyph_shadow) = glyph_colours(Item::Battery);
    let battery = frame.battery.map(|(_, g)| g);
    if glyphs.battery_glyph != battery {
        glyphs.battery = 0;
        glyphs.battery_glyph = battery;
    }
    let (which, rect) = frame
        .battery
        .map_or((Glyph::Battery5, None), |(rect, g)| (g, Some(rect)));
    glyph_quads(
        glass,
        which,
        rect,
        (IMAGE_BATTERY, QUAD_BATTERY, QUAD_BATTERY_SHADOW),
        &mut glyphs.battery,
        colour,
        glyph_shadow,
    );
    // The tray chevron points left while the icons are hidden ("show") and right while they are shown ("hide"): another
    // direction is rasterised again at the same size. The "more" item is a chevron pointing down (the popover opens under it).
    let (colour, glyph_shadow) = glyph_colours(Item::Tray);
    let chevron = if frame.tray_open {
        Glyph::ChevronRight
    } else {
        Glyph::ChevronLeft
    };
    if glyphs.tray_glyph != Some(chevron) {
        glyphs.tray = 0;
        glyphs.tray_glyph = Some(chevron);
    }
    glyph_quads(
        glass,
        chevron,
        frame.tray,
        (IMAGE_TRAY, QUAD_TRAY, QUAD_TRAY_SHADOW),
        &mut glyphs.tray,
        colour,
        glyph_shadow,
    );
    // The "more" item and the icons have no glass plate: they take the ink the bar's own backdrop asks for.
    let (more_colour, more_shadow) = glyph_colours(Item::TrayMore);
    glyph_quads(
        glass,
        Glyph::ChevronDown,
        frame.tray_more,
        (IMAGE_MORE, QUAD_MORE, QUAD_MORE_SHADOW),
        &mut glyphs.more,
        more_colour,
        more_shadow,
    );
    tray_icon_quads(glass, frame, tray, colours(Item::TrayIcon(0)).0);
}

/// The tip's distance under the bar, at 100 %.
const TIP_GAP: i32 = 3;

/// The system's tick count, wrapping (the double-click clock).
fn tick_ms() -> u32 {
    // SAFETY: a plain call.
    unsafe { windows::Win32::System::SystemInformation::GetTickCount() }
}

fn double_click_ms() -> u32 {
    // SAFETY: a plain call.
    unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetDoubleClickTime() }
}

// --- Start ------------------------------------------------------------------------------------------------------------

/// Opens Start for a click of the user (the top bar's Windows glyph, the dock's Start button): the post, and the check
/// after [`system::START_CHECK_MS`] that taps the Win key when it did not come up (`WM_TIMER` of [`TIMER_START`], which
/// [`owns_message`] routes to [`TopBars::on_message`] whether or not a top bar exists).
///
/// Every call first cancels the check of an earlier click (a double click, or a click after a right click), whatever
/// this one does; `monitor` is the dock's monitor (`None`: the primary taskbar).
pub fn open_start(monitor: Option<Rect>) {
    kill_timer(TIMER_START);
    if system::open_start_on(monitor) == system::StartOutcome::Posted {
        set_timer(TIMER_START, system::START_CHECK_MS);
    }
}

/// Whether Start is the foreground window (`dock::start_gate`).
pub fn start_is_front() -> bool {
    system::start_is_front()
}

/// Closes the open Start menu so a menu of the dock can open (the same post as [`open_start`], which toggles; no Win key,
/// and the check of an earlier Start click is cancelled). `false`: the post was refused.
pub fn close_start(monitor: Option<Rect>) -> bool {
    kill_timer(TIMER_START);
    system::close_start_on(monitor)
}

/// The dock Start button's right click: Win+X, after cancelling a pending Start check.
pub fn open_power_menu() {
    kill_timer(TIMER_START);
    system::open_power_menu();
}

// --- timers -----------------------------------------------------------------------------------------------------------

fn set_timer(id: usize, ms: u32) {
    let app = msgs::app_hwnd();
    if app != 0 {
        // SAFETY: our own window; setting the same id again restarts the timer, which is what a one-shot re-arm wants.
        unsafe { SetTimer(Some(HWND(app as *mut _)), id, ms, None) };
    }
}

/// Posts `msg` to the app window from any thread (a worker, or a window procedure's relay).
fn post_to_app(msg: u32, wp: usize) {
    let app = msgs::app_hwnd();
    if app != 0 {
        // SAFETY: a plain call; a window that is gone makes it fail, which is fine.
        let _ = unsafe { PostMessageW(Some(HWND(app as *mut _)), msg, WPARAM(wp), LPARAM(0)) };
    }
}

fn kill_timer(id: usize) {
    let app = msgs::app_hwnd();
    if app != 0 {
        // SAFETY: our own window and timer id; killing a timer that does not exist is an error value only.
        let _ = unsafe { KillTimer(Some(HWND(app as *mut _)), id) };
    }
}

/// The next clock tick: just after the next minute (second) boundary.
fn arm_clock(settings: &Settings) {
    set_timer(TIMER_CLOCK, clock::ms_until_next_tick_now(&settings.clock));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picture(name: &str, luma: f32) -> Sample {
        Sample::Picture {
            luma,
            path: format!(r"C:\x\native-wallpaper\{name}").into(),
            position: wallpaper::Position::Fill,
        }
    }

    #[test]
    fn the_layer_wins_when_it_answers_and_names_only_the_file() {
        let mut given = None;
        let r = select(picture("black.bmp", 0.0), |f| {
            given = f.map(Path::to_path_buf);
            Some(0.13)
        });
        assert_eq!(
            r,
            Reading::Layer {
                luma: 0.13,
                file: Some("black.bmp".into())
            }
        );
        assert_eq!(r.luma(), Some(0.13));
        assert!(given.is_some_and(|p| p.ends_with("black.bmp")));
    }

    #[test]
    fn the_file_stays_when_the_layer_has_no_answer() {
        let file = picture("sky.jpg", 0.62);
        let r = select(file.clone(), |f| {
            assert!(f.is_some_and(|p| p.ends_with("sky.jpg")));
            None
        });
        assert_eq!(r, Reading::File(file));
        assert_eq!(r.luma(), Some(0.62));
    }

    #[test]
    fn a_wallpaper_without_a_file_can_still_take_the_layer() {
        // A solid colour or an unreadable file: the layer is asked without a path (it decides by the window tree).
        let r = select(Sample::Colour { luma: 0.0 }, |f| {
            assert!(f.is_none());
            Some(0.4)
        });
        assert_eq!(
            r,
            Reading::Layer {
                luma: 0.4,
                file: None
            }
        );
        let r = select(Sample::Unavailable("x".into()), |_| None);
        assert_eq!(r, Reading::File(Sample::Unavailable("x".into())));
        assert_eq!(r.luma(), None);
    }

    #[test]
    fn the_click_table() {
        use Button::{Left, Right};
        assert_eq!(action(Left, Item::Logo), Some(Action::Start));
        assert_eq!(action(Right, Item::Logo), Some(Action::DbbMenu));
        assert_eq!(action(Left, Item::AppName), Some(Action::AppMenu));
        assert_eq!(action(Right, Item::AppName), None);
        assert_eq!(action(Left, Item::Clock), Some(Action::Calendar));
        assert_eq!(action(Right, Item::Clock), None);
        assert_eq!(action(Left, Item::Bell), Some(Action::Notifications));
        assert_eq!(action(Right, Item::Bell), None);
        assert_eq!(action(Left, Item::Volume), Some(Action::VolumePopover));
        assert_eq!(action(Right, Item::Volume), None);
        assert_eq!(action(Left, Item::Network), Some(Action::NetworkPopover));
        assert_eq!(action(Right, Item::Network), None);
        assert_eq!(action(Left, Item::Battery), Some(Action::BatteryPopover));
        assert_eq!(action(Right, Item::Battery), None);
        // The chevron shows or hides the icons; the popover with all of them is behind a right click and the "more" item.
        assert_eq!(action(Left, Item::Tray), Some(Action::TrayToggle));
        assert_eq!(action(Right, Item::Tray), Some(Action::TrayPopover));
        assert_eq!(action(Left, Item::TrayMore), Some(Action::TrayPopover));
        assert_eq!(action(Right, Item::TrayMore), None);
        // An icon's clicks are the app's: they are not in the table.
        assert_eq!(action(Left, Item::TrayIcon(0)), None);
        assert_eq!(action(Right, Item::TrayIcon(0)), None);
    }

    #[test]
    fn the_chevrons_state_survives_until_the_file_is_read_back_and_a_file_edit_wins() {
        let mut seen = false;
        // Start: the file says collapsed.
        assert!(!follow_setting(false, &mut seen, false, false));
        // The chevron flipped it to expanded; an icon came in before the file was read back: the file still says collapsed.
        assert!(follow_setting(false, &mut seen, true, true), "not undone");
        // The write is read back.
        assert!(follow_setting(true, &mut seen, true, false));
        assert!(seen);
        // Another icon later: still expanded.
        assert!(follow_setting(true, &mut seen, true, false));
        // The user edits the file to collapsed: the file wins over the bar's state.
        assert!(!follow_setting(false, &mut seen, true, false));
        // The file says expanded at start (a saved state): the first read adopts it.
        let mut fresh = false;
        assert!(follow_setting(true, &mut fresh, false, false));
    }

    #[test]
    fn an_echo_older_than_the_last_click_is_ignored_until_that_clicks_write_is_over() {
        // The file said expanded; two quick clicks: collapsed, then expanded again. The first write is read back while the
        // second is not written yet: the file says collapsed, the bar must stay expanded.
        let mut seen = true;
        assert!(
            follow_setting(false, &mut seen, true, true),
            "the older write's echo is not the bar's state"
        );
        assert!(seen, "and it is not remembered as seen");
        // The second write lands: the file says expanded again, the same as the bar.
        assert!(follow_setting(true, &mut seen, true, true));
        // With no write pending an edit of the file wins, as before.
        assert!(!follow_setting(false, &mut seen, true, false));
        // A click's own value read back while its write is not over (a watcher that fires between the rename and the
        // worker's last line) is adopted: it is the click's value.
        let mut seen = false;
        assert!(follow_setting(true, &mut seen, true, true));
        assert!(seen);
    }

    fn icon(uid: u32, tip: &str, picture: Option<u8>) -> IconView {
        IconView {
            key: IconKey::Id {
                hwnd: 0x100 + uid as isize,
                uid,
            },
            hwnd: 0x100 + uid as isize,
            uid,
            version: 4,
            callback_msg: 0x400 + uid,
            tip: tip.into(),
            show_tip: false,
            image: picture.map(|p| {
                std::sync::Arc::new(crate::tray::model::Image::new(1, 1, vec![p, p, p, 255]))
            }),
            pid: 4000 + uid,
        }
    }

    fn row(icons: Vec<IconView>) -> Option<TrayView> {
        Some(TrayView { icons })
    }

    #[test]
    fn only_what_is_drawn_of_the_tray_row_is_in_the_draw_key() {
        let base = vec![
            icon(1, "one", Some(1)),
            icon(2, "two", Some(2)),
            icon(3, "three", Some(3)),
        ];
        // `open`: some bar shows the icons.
        let key = |v: &Option<TrayView>, drawn, open| draw_key(v.as_ref(), drawn, open);
        let a = row(base.clone());
        // Only the tip text changed (an app that updates it every second, a download's progress).
        let mut tips = base.clone();
        tips[0].tip = "one: 41%".into();
        tips[2].tip = "three: now".into();
        assert_eq!(
            key(&a, 3, true),
            key(&row(tips), 3, true),
            "a tip-only change draws nothing"
        );
        // A callback, a version, the tip flag are not drawn either.
        let mut other = base.clone();
        other[1].callback_msg += 1;
        other[1].version = 3;
        other[1].show_tip = true;
        assert_eq!(key(&a, 3, true), key(&row(other), 3, true));
        // A picture of a drawn icon, the order, the count and the expanded state are.
        let mut pic = base.clone();
        pic[1].image = icon(2, "two", Some(9)).image;
        assert_ne!(
            key(&a, 3, true),
            key(&row(pic.clone()), 3, true),
            "a picture of a drawn icon"
        );
        let mut order = base.clone();
        order.swap(0, 1);
        assert_ne!(key(&a, 3, true), key(&row(order), 3, true), "the order");
        assert_ne!(
            key(&a, 3, true),
            key(&row(base[..2].to_vec()), 3, true),
            "one icon fewer"
        );
        assert_ne!(
            key(&a, 3, true),
            key(&row(base.clone()), 3, false),
            "collapsed"
        );
        assert_ne!(key(&a, 3, true), key(&None, 3, true), "no row at all");
        // An icon that is not drawn (the bar is too narrow: it is in the popover) changes nothing visible; collapsed, none is.
        assert_eq!(
            key(&a, 2, true),
            key(
                &row({
                    let mut hidden = pic.clone();
                    hidden[1].image = base[1].image.clone();
                    hidden[2].image = icon(3, "three", Some(7)).image;
                    hidden
                }),
                2,
                true
            ),
            "the third icon is not drawn"
        );
        let mut quiet = base.clone();
        quiet[0].image = icon(1, "one", Some(8)).image;
        assert_eq!(
            key(&row(base), 3, false),
            key(&row(quiet), 3, false),
            "collapsed: no picture is drawn"
        );
    }

    #[test]
    fn a_tip_only_change_takes_the_latest_list_and_draws_nothing_and_a_new_picture_draws() {
        let mut bars = TopBars::new();
        // One bar shows its icons.
        bars.states.insert("D1".into(), BarState::new(true));
        let base = vec![icon(1, "one", Some(1)), icon(2, "two", Some(2))];
        assert!(bars.take_tray(row(base.clone())), "the row appeared");
        assert!(!bars.take_tray(row(base.clone())), "the same list again");
        let mut tips = base.clone();
        tips[1].tip = "two: 90%".into();
        assert!(!bars.take_tray(row(tips)), "a tip-only change: no redraw");
        assert_eq!(
            bars.status.tray.as_ref().map(|t| t.icons[1].tip.as_str()),
            Some("two: 90%"),
            "but the gestures and tips see it"
        );
        let mut pic = base.clone();
        pic[0].image = icon(1, "one", Some(5)).image;
        assert!(bars.take_tray(row(pic)), "a new picture is drawn");
        // The only bar that showed the icons hides them: the key changed, and a list change after it draws no pictures.
        bars.states.get_mut("D1").unwrap().tray_shown = false;
        assert!(bars.take_tray(row(base.clone())), "the row closed");
        assert!(bars.take_tray(None), "the row is gone");
        assert!(!bars.take_tray(None));
    }

    #[test]
    fn each_monitors_bar_has_its_own_tray_state_and_a_click_changes_only_that_one() {
        use dbb_config::TrayExpanded;
        const D1: &str = r"\\.\DISPLAY1";
        const D2: &str = r"\\.\DISPLAY2";
        // The file says: expanded on DISPLAY2 only. A bar made now starts with its monitor's value.
        let mut file = TrayExpanded::default();
        file.set(D2, true);
        let (mut one, mut two) = (BarState::new(file.get(D1)), BarState::new(file.get(D2)));
        assert!(!one.tray_shown && two.tray_shown);
        // A click on DISPLAY1's chevron: its bar flips, the other one does not.
        one.tray_shown = true;
        assert!(one.tray_shown && two.tray_shown);
        // The write lands (DISPLAY1 expanded as well); the file is read back: nothing differs from what the bars show.
        file.set(D1, true);
        assert!(follow_setting(
            file.get(D1),
            &mut one.tray_seen,
            one.tray_shown,
            false
        ));
        assert!(follow_setting(
            file.get(D2),
            &mut two.tray_seen,
            two.tray_shown,
            false
        ));
        assert!(one.tray_seen && two.tray_seen);
        // The user collapses DISPLAY2 in the file: only that bar follows.
        file.set(D2, false);
        assert!(follow_setting(
            file.get(D1),
            &mut one.tray_seen,
            one.tray_shown,
            false
        ));
        assert!(!follow_setting(
            file.get(D2),
            &mut two.tray_seen,
            two.tray_shown,
            false
        ));
        // The state of a monitor that has no bar yet is read from the file when its bar is made.
        assert!(
            BarState::new(file.get(D1)).tray_shown
                && !BarState::new(file.get("\\\\.\\DISPLAY3")).tray_shown
        );
    }

    #[test]
    fn the_tray_slots_are_clear_of_the_fixed_ones_and_of_each_other() {
        let fixed_quads = [
            QUAD_LOGO,
            QUAD_BELL,
            QUAD_LOGO_SHADOW,
            QUAD_BELL_SHADOW,
            QUAD_VOLUME,
            QUAD_NETWORK,
            QUAD_BATTERY,
            QUAD_TRAY,
            QUAD_TRAY_SHADOW,
            QUAD_MORE_PLATE,
            QUAD_MORE,
            QUAD_MORE_SHADOW,
            QUAD_STRIP_LINE,
        ];
        let ranges = [
            (QUAD_TRAY_PLATE, QUAD_TRAY_PLATE + MAX_INLINE),
            (QUAD_TRAY_ICON, QUAD_TRAY_ICON + MAX_INLINE),
        ];
        for s in fixed_quads {
            assert!(ranges.iter().all(|(a, b)| s < *a || s >= *b), "quad {s}");
        }
        assert!(
            ranges[0].1 <= ranges[1].0,
            "the plates and the pictures do not overlap"
        );
        const {
            assert!(
                IMAGE_MORE != IMAGE_TRAY && IMAGE_TRAY_ICON > IMAGE_MORE,
                "the images of the icons come after the fixed ones"
            )
        };
        // The popover's pin button numbers its slots from 900: clear of ours too.
        const { assert!(QUAD_TRAY_ICON + MAX_INLINE < 900) };
    }

    #[test]
    fn every_item_has_its_own_plate_and_the_slots_do_not_overlap() {
        // The plates take the quad slots 0.. in the order of ITEMS; the glyphs and their shadows come after them.
        let glyph_slots = [
            QUAD_LOGO,
            QUAD_BELL,
            QUAD_LOGO_SHADOW,
            QUAD_BELL_SHADOW,
            QUAD_VOLUME,
            QUAD_VOLUME_SHADOW,
            QUAD_NETWORK,
            QUAD_NETWORK_SHADOW,
            QUAD_BATTERY,
            QUAD_BATTERY_SHADOW,
            QUAD_TRAY,
            QUAD_TRAY_SHADOW,
            QUAD_STRIP_LINE,
        ];
        assert!(glyph_slots.iter().all(|s| *s >= ITEMS.len()));
        for (i, a) in glyph_slots.iter().enumerate() {
            assert!(glyph_slots[i + 1..].iter().all(|b| a != b));
        }
        assert!(
            ITEMS.contains(&Item::Volume)
                && ITEMS.contains(&Item::Network)
                && ITEMS.contains(&Item::Battery)
                && ITEMS.contains(&Item::Tray)
        );
        let images = [
            IMAGE_LOGO,
            IMAGE_BELL,
            IMAGE_VOLUME,
            IMAGE_NETWORK,
            IMAGE_BATTERY,
            IMAGE_TRAY,
        ];
        for (i, a) in images.iter().enumerate() {
            assert!(images[i + 1..].iter().all(|b| a != b));
        }
        let texts = [TEXT_NAME, TEXT_TITLE, TEXT_CLOCK, TEXT_BATTERY];
        for (i, a) in texts.iter().enumerate() {
            assert!(texts[i + 1..].iter().all(|b| a != b));
        }
    }

    #[test]
    fn an_element_with_its_own_plate_takes_the_glass_scheme_and_the_others_keep_the_wallpaper() {
        // Light glass (scheme 1) over a dark wallpaper (light ink): the wallpaper asks for light text, the glass for dark.
        let glass = Look {
            scheme: 1.0,
            opacity: 0.7,
            ..Look::default()
        };
        let wallpaper = Some(Ink::Light);
        let none = ItemBackground::default();
        let clock = ItemBackground {
            clock: true,
            ..none
        };
        let at = |item, look: &Look, full, b: &ItemBackground, pct| {
            ink_of(item, look, wallpaper, full, b, pct)
        };
        for item in ITEMS {
            assert_eq!(
                at(item, &glass, false, &none, 70),
                Ink::Light,
                "{item:?}: no glass, the wallpaper decides"
            );
            assert_eq!(
                at(item, &glass, true, &none, 70),
                Ink::Dark,
                "{item:?}: the whole strip decides for everything"
            );
        }
        for item in ITEMS {
            let want = if item == Item::Clock {
                Ink::Dark
            } else {
                Ink::Light
            };
            assert_eq!(
                at(item, &glass, false, &clock, 70),
                want,
                "{item:?}: only the plated element follows the glass"
            );
        }
        // Every toggle maps to its own element.
        let b = ItemBackground {
            windows: true,
            app: true,
            tray: true,
            volume: true,
            network: true,
            battery: true,
            bell: true,
            clock: false,
        };
        for item in ITEMS {
            let want = if item == Item::Clock {
                Ink::Light
            } else {
                Ink::Dark
            };
            assert_eq!(at(item, &glass, false, &b, 70), want, "{item:?}");
        }
        // The same rule as the strip's: a faint glass leaves the text to the wallpaper, 0 % has no plate at all, the tint
        // (transparency off) is opaque, and high contrast follows its window colour.
        let faint = Look {
            opacity: 0.2,
            ..glass
        };
        assert_eq!(at(Item::Clock, &faint, false, &clock, 20), Ink::Light);
        assert_eq!(at(Item::Clock, &glass, false, &clock, 0), Ink::Light);
        assert_eq!(
            at(
                Item::Clock,
                &Look {
                    opacity: 0.1,
                    paint: Paint::Tint,
                    ..glass
                },
                false,
                &clock,
                10
            ),
            Ink::Dark
        );
        let hc = Look {
            paint: Paint::HighContrast([1.0; 3]),
            scheme: 0.0,
            ..glass
        };
        assert_eq!(at(Item::Clock, &hc, false, &none, 70), Ink::Dark);
    }

    #[test]
    fn the_status_items_start_hidden() {
        let s = Status::default();
        assert!(
            s.volume.is_none() && s.network.is_none() && s.battery.is_none() && s.tray.is_none()
        );
        assert!(TopBars::new().status == s);
    }

    #[test]
    fn the_messages_of_the_top_bar_are_recognised() {
        assert!(owns_message(WM_APP_CLOCK, 0) && owns_message(WM_APP_WALLPAPER, WALLPAPER_READ));
        assert!(
            owns_message(WM_TIMER, TIMER_CLOCK)
                && owns_message(WM_TIMER, TIMER_START)
                && owns_message(WM_TIMER, TIMER_WALLPAPER)
        );
        assert!(owns_message(WM_TIMER, TIMER_TRAY_DWELL));
        assert!(!owns_message(WM_TIMER, 1) && !owns_message(WM_TIMER, 2));
        assert!(!owns_message(msgs::WM_APP_SYSTEM, TIMER_CLOCK));
    }

    #[test]
    fn the_ids_do_not_clash_with_the_skeleton_or_the_dock() {
        for taken in [
            msgs::WM_APP_ABN,
            msgs::WM_APP_APPBAR,
            msgs::WM_APP_MONITORS,
            msgs::WM_APP_FULLSCREEN,
            msgs::WM_APP_QUIT,
            msgs::WM_APP_SYSTEM,
            msgs::WM_APP_TASKBAR,
            msgs::WM_APP_RESTART,
        ] {
            assert!(taken != WM_APP_CLOCK && taken != WM_APP_WALLPAPER);
        }
        let own = [WM_APP_CLOCK, WM_APP_WALLPAPER];
        assert_ne!(own[0], own[1]);
        assert!(!crate::dock::wm::owns(WM_APP_CLOCK) && !crate::dock::wm::owns(WM_APP_WALLPAPER));
        for taken in [
            msgs::TIMER_RELAYOUT,
            msgs::TIMER_FULLSCREEN_RESTORE,
            crate::dock::wm::TIMER_STARTING,
        ] {
            assert!(
                ![TIMER_CLOCK, TIMER_START, TIMER_WALLPAPER, TIMER_TRAY_DWELL].contains(&taken)
            );
        }
    }

    #[test]
    fn forgetting_a_bar_that_never_existed_is_harmless() {
        let mut t = TopBars::new();
        t.forget("\\\\.\\DISPLAY9");
        assert!(t.states.is_empty());
    }
}

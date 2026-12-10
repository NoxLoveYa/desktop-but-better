//! The content of the top bar as pure layout (docs/shell-design.md 6.4 and 12a, `visual-design.md` §2).
//!
//! The bar is the macOS menu bar: glyphs and text over the wallpaper (or over one glass strip, `top_bar.background`),
//! and a rounded translucent plate behind the item the pointer is on.
//!
//! ```text
//! [Windows] Finder  Documents - Projects…   Fri 4 Dec 21:42   [stats] [display] [speaker] [bluetooth] [network] [battery 83%] [FR] [bell]
//!   logo    name    title (70 %, ellipsis)   clock, centred   CPU 12%  sun      volume    bluetooth   network    battery      keyboard bell
//! ```
//!
//! The clock is centred on the bar. The status items (the tray row, stats, display, microphone, volume, Bluetooth, network,
//! battery and keyboard) sit in the right group with the bell at the far edge, in the order of `visual-design.md` 4,
//! `docs/status-items-extra.md` 3.1 and `docs/audio-items.md` 5.1 (tray row, stats, display, microphone, volume, Bluetooth,
//! network, battery, keyboard, bell). The microphone is left of the speaker, so the speaker never moves when the microphone
//! comes or goes; only what is left of it shifts.
//! The tray row is a chevron and, when expanded, the tray icons after it (the ones that fit, then a "more" item; see
//! [`super::tray_row`]). On a narrow bar the left text is cut first; then the right group gives up items, from the one
//! nearest the clock, so it never reaches the clock; a clock that would touch the logo is left out.
//!
//! [`compose`] turns the texts and the strip size into a [`Frame`]: the glyph boxes, one label per text and the click
//! areas (which are also the plates), all in window pixels. Text widths come from a [`Measure`] (GDI in the shell, a
//! fake in the tests), so the title is cut by an ellipsis before it reaches the clock.

use dbb_win::{glyph::Glyph, text::TextStyle};

mod background;
mod fit;
mod left;
mod media;
mod plates;
mod shift;
mod stats;
mod status;
mod tray;

pub use background::{background, background_shown, strip_line};
pub use left::left_text;
pub use media::{MediaBoxes, SliderBoxes, COVER_PX as MEDIA_COVER_PX};
pub use plates::{has_plate, plate_reserve, plates};
pub use stats::{SparkBox, StatSegment, StatsInputs, StatsPlaced, SPARK_BARS};

use fit::Cursor;
use left::{centre_clock, left_texts};
use media::MediaPlaced;
use plates::plate_inset_y;
use status::StatusItems;
use tray::TrayItems;

use super::media_row::MediaInputs;
use super::tray_row::TrayRow;
use crate::bar::{scale, Rect};
use crate::battery;
use crate::microphone::MicView;

/// Transparent pixels `dbb_win::text` adds on every side of a label image.
pub const TEXT_PAD: i32 = 2;

// Design sizes at 100 %.
/// Space between the screen edge and the first (last) plate.
const EDGE: i32 = 8;
/// Padding inside a plate, left and right of its content. Two neighbouring items are `2 * PAD_X` of ink apart.
const PAD_X: i32 = 7;
/// Space between a plate and the top and bottom of the strip.
const PLATE_INSET_Y: i32 = 2;
/// The text of the strip keeps at least this much above and below its ink.
const TEXT_INSET_Y: i32 = 3;
const TEXT_PX: i32 = 13;
/// The Windows glyph's box (the drawing inside it is 3/4 of the side).
const LOGO_PX: i32 = 18;
/// The smallest text of the bar at any `top_bar.scale`.
pub const MIN_TEXT_PX: i32 = 12;
const BELL_PX: i32 = 16;
/// The speaker's box (the drawing inside it spans about 80 % of the side).
const VOLUME_PX: i32 = 18;
/// The display item's box: the speaker's.
const DISPLAY_PX: i32 = VOLUME_PX;
/// The Bluetooth rune's box: the network glyph's.
const BLUETOOTH_PX: i32 = 18;
/// The microphone item's box: the speaker's.
const MIC_PX: i32 = VOLUME_PX;
/// The orange in-use dot's diameter, and how far its centre is in from the glyph box's top-right corner.
const MIC_DOT_PX: i32 = 6;
const MIC_DOT_INSET: i32 = 2;
/// The network glyph's box.
const NETWORK_PX: i32 = 18;
/// The battery glyph's box (the outline is wider than tall: its drawing spans 84 % of the side).
const BATTERY_PX: i32 = 20;
/// Between the battery glyph's box and the percentage.
const BATTERY_GAP: i32 = 2;
/// The tray chevron's box (the drawing inside it spans about 60 % of the side).
const TRAY_PX: i32 = 16;
/// A tray icon's picture in the bar: the size of the other status items' glyphs.
const TRAY_ICON_PX: i32 = 18;
/// The smallest gap between the clock and what is left of it (the logo, the left text) and right of it (the right group).
const GROUP_GAP: i32 = 12;
/// The room a glass plate behind one element keeps to the top and bottom of the window: the overlay's dark line needs
/// 2 px around a normal glass piece (`look::overlay_params` refuses less).
const PLATE_GLASS_ROOM: i32 = 2;
/// A title narrower than this is dropped instead of cut; the same for the app name.
const MIN_TITLE: i32 = 48;
const MIN_NAME: i32 = 40;

/// What the user can point at.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Item {
    /// The Windows glyph: left click opens Start, right click the dbb menu.
    Logo,
    AppName,
    Clock,
    Bell,
    /// The speaker: the wheel changes the volume, a click opens the volume popover.
    Volume,
    /// The brightness sun, left of the microphone (or of the speaker without one): a click opens the display popover (no
    /// wheel).
    Display,
    /// The microphone, left of the speaker: a left click mutes it, a right click opens its popover (no wheel).
    Microphone,
    /// The Wi-Fi fan, Ethernet or the crossed fan: a click opens the network popover.
    Network,
    /// The Bluetooth rune, left of the network item: a click opens the Bluetooth popover.
    Bluetooth,
    /// The battery and its percentage: a click opens the battery popover.
    Battery,
    /// The input language (`FR`), right of the battery: a click opens the keyboard popover.
    Keyboard,
    /// The CPU, GPU and temperature text, innermost of the status items: a click opens the stats popover.
    Stats,
    /// The chevron at the left end of the tray row: a click shows or hides the icons (`top_bar.tray_expanded` of the bar's monitor), a right click
    /// opens the popover with all of them.
    Tray,
    /// Tray icon number `n` (in the order apps added them), drawn in the bar while the row is expanded.
    TrayIcon(u16),
    /// The "more" item at the right end of an expanded row that did not fit every icon: it opens the popover.
    TrayMore,
    /// The media item's cover and text: a click opens the media popover.
    MediaInfo,
    /// The media item's previous, play/pause and next buttons.
    MediaPrev,
    MediaPlay,
    MediaNext,
    /// The media item's volume slider: a press or a drag sets the playing app's volume, the wheel steps it.
    MediaVolume,
}

/// How wide a line of text is drawn.
pub trait Measure {
    /// The size of the label image (padding included) `text` gets in `style`, which may carry a width limit; `None`
    /// when nothing can be drawn (empty text, a limit narrower than an ellipsis, GDI refused).
    fn image(&self, text: &str, style: TextStyle) -> Option<[i32; 2]>;
}

/// Everything the layout depends on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Inputs {
    /// Width of the bar window.
    pub window_w: i32,
    /// The reserved strip (= the window), `top_bar.height_px` at this scale.
    pub strip_h: i32,
    pub dpi: u32,
    /// The front app of this monitor; `None`: only the logo.
    pub name: Option<String>,
    /// Its window title; `None` when `top_bar.window_title` is off or the title adds nothing.
    pub title: Option<String>,
    pub clock: String,
    /// `top_bar.notification_icon`.
    pub bell: bool,
    /// The speaker the volume item shows (`crate::volume::glyph_for`); `None`: no volume item (the setting is off, or
    /// there is no output device).
    pub volume: Option<Glyph>,
    /// The display item is on (`top_bar.display`): its glyph never changes.
    pub display: bool,
    /// The microphone item (`crate::microphone::view`); `None`: no item (the setting is off, there is no capture device, or
    /// it is not in use and not muted).
    pub microphone: Option<MicView>,
    /// The glyph the network item shows (`crate::network::glyph_for`); `None`: no network item (the setting is off, or
    /// the system's network service does not answer).
    pub network: Option<Glyph>,
    /// The glyph the Bluetooth item shows (`crate::bluetooth::glyph_for`); `None`: no item (the setting is off, or the PC has
    /// no Bluetooth).
    pub bluetooth: Option<Glyph>,
    /// The keyboard item's text (`crate::keyboard::item_for`); `None`: no item (the setting is off, or one input method).
    pub keyboard: Option<String>,
    /// The stats item's segments (`top_bar::stats_item::inputs`); `None`: no item.
    pub stats: Option<StatsInputs>,
    /// The battery glyph and percentage (`crate::battery::item_for`); `None`: no battery item (the setting is off, or
    /// the machine has no battery).
    pub battery: Option<battery::Item>,
    /// The tray row: `None` when `top_bar.tray` is off or no tray icon is visible, else whether it is expanded and how many
    /// icons there are.
    pub tray: Option<TrayRow>,
    /// The media item (`top_bar.media` is on and a session is shown); `None`: no item.
    pub media: Option<MediaInputs>,
}

/// One line of text: the image's top-left corner in window pixels and its style (with the width limit that cuts it).
#[derive(Clone, Debug, PartialEq)]
pub struct Label {
    pub text: String,
    pub style: TextStyle,
    pub origin: [f32; 2],
    pub opacity: f32,
}

/// A click and hover area (the plate), window pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Area {
    pub item: Item,
    pub rect: Rect,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Frame {
    /// The Windows glyph's box (a square), window pixels.
    pub logo: Rect,
    pub name: Option<Label>,
    pub title: Option<Label>,
    pub clock: Option<Label>,
    /// The bell glyph's box (a square), window pixels.
    pub bell: Option<Rect>,
    /// The speaker's box (a square), window pixels, and the glyph it shows.
    pub volume: Option<(Rect, Glyph)>,
    /// The display item's glyph box (a square), window pixels; its glyph is `Glyph::Brightness`.
    pub display: Option<Rect>,
    /// The microphone item's boxes.
    pub microphone: Option<MicBoxes>,
    /// The network glyph's box (a square), window pixels, and the glyph it shows.
    pub network: Option<(Rect, Glyph)>,
    /// The Bluetooth rune's box (a square), window pixels, and the glyph it shows.
    pub bluetooth: Option<(Rect, Glyph)>,
    /// The keyboard item's text: the item is this text in its plate (`Item::Keyboard`).
    pub keyboard_text: Option<Label>,
    /// The stats item's texts and graphs (its plate is `Item::Stats`).
    pub stats: Option<StatsPlaced>,
    /// The battery glyph's box (a square), window pixels, and the glyph it shows.
    pub battery: Option<(Rect, Glyph)>,
    /// The percentage beside the battery; `None` without a battery item, or when the text cannot be drawn.
    pub battery_text: Option<Label>,
    /// The tray chevron's box (a square), window pixels.
    pub tray: Option<Rect>,
    /// The plate of the app name widened to the window title, when one is shown (`top_bar.item_background.app`); the
    /// click area stays the name's.
    pub app_island: Option<Rect>,
    /// The chevron points right (the icons are shown, a click hides them); else left.
    pub tray_open: bool,
    /// The pictures of the tray icons drawn in the bar (squares), window pixels, left to right: icon `n` is the `n`-th of the
    /// list the bar was given.
    pub tray_icons: Vec<Rect>,
    /// The glyph box of the "more" item that follows them when not every icon fits.
    pub tray_more: Option<Rect>,
    /// The media item's boxes; `None`: no item (the setting is off, there is no session, or no room).
    pub media: Option<MediaBoxes>,
    /// The media item's title and artist; `None`: dropped (or none to show).
    pub media_title: Option<Label>,
    pub media_artist: Option<Label>,
    /// Click and hover areas, left to right.
    pub areas: Vec<Area>,
}

impl Frame {
    /// The item under a point of the window, if any. A disabled media button is under no pointer: no hover, no click.
    pub fn item_at(&self, x: i32, y: i32) -> Option<Item> {
        self.areas
            .iter()
            .find(|a| {
                x >= a.rect.left
                    && x < a.rect.right
                    && y >= a.rect.top
                    && y < a.rect.bottom
                    && self.media.as_ref().is_none_or(|m| m.enabled(a.item))
            })
            .map(|a| a.item)
    }

    /// The plate of an item.
    pub fn area(&self, item: Item) -> Option<Rect> {
        self.areas.iter().find(|a| a.item == item).map(|a| a.rect)
    }
}

/// The microphone item: its glyph box (a square), the glyph, and the in-use dot (a square the dot's diameter, centred near the
/// glyph's top-right corner) while an app captures. All window pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MicBoxes {
    pub glyph: Rect,
    pub kind: Glyph,
    pub dot: Option<Rect>,
}

/// A measured line: the width of its ink and the size of its label image.
#[derive(Clone, Copy)]
struct Placed {
    ink_w: i32,
    img: [i32; 2],
}

fn place(measure: &dyn Measure, text: &str, style: TextStyle) -> Option<Placed> {
    let img = measure.image(text, style)?;
    Some(Placed {
        ink_w: (img[0] - 2 * TEXT_PAD).max(0),
        img,
    })
}

/// The ink width of `text` with each of its digits replaced by the widest digit of the face (a proportional face has
/// digits of different widths): the room a clock needs whatever time it shows. `0` when it cannot be measured.
fn reserved_ink_w(measure: &dyn Measure, text: &str, style: TextStyle) -> i32 {
    let widest = ('0'..='9')
        .filter_map(|d| measure.image(&d.to_string(), style).map(|img| (img[0], d)))
        .max_by_key(|(w, _)| *w)
        .map(|(_, d)| d);
    let Some(widest) = widest else { return 0 };
    let wide: String = text
        .chars()
        .map(|c| if c.is_ascii_digit() { widest } else { c })
        .collect();
    place(measure, &wide, style).map_or(0, |p| p.ink_w)
}

/// The style cut to `ink` pixels of text.
fn cut(style: TextStyle, ink: i32) -> TextStyle {
    style.with_max_width((ink.max(0) + 2 * TEXT_PAD) as u32)
}

/// The text styles of the bar at `dpi`: Semibold app name, Regular title and clock. Text follows the scale but never
/// gets smaller than [`MIN_TEXT_PX`]: below that the glyphs are not readable (the strip grows instead, see
/// [`min_strip_h`]).
pub struct Styles {
    pub name: TextStyle,
    pub text: TextStyle,
}

pub fn styles(dpi: u32) -> Styles {
    let px = scale(TEXT_PX, dpi).max(MIN_TEXT_PX) as u32;
    Styles {
        name: TextStyle::semibold(px),
        text: TextStyle::regular(px),
    }
}

/// The thinnest strip that holds the text: the ink height of the taller line (from the measured images, so it
/// follows the face) and the inset above and below. `top_bar.height_px` at this scale is used when it is more.
pub fn min_strip_h(dpi: u32, measure: &dyn Measure) -> i32 {
    let st = styles(dpi);
    let ink = [("Ag", st.name), ("Ag", st.text)]
        .into_iter()
        .filter_map(|(t, style)| measure.image(t, style))
        .map(|img| img[1] - 2 * TEXT_PAD)
        .max()
        .unwrap_or(0);
    ink + 2 * scale(TEXT_INSET_Y, dpi)
}

/// The sizes one [`compose`] call lays out with, and the boxes every item is made of.
struct Geo {
    strip_h: i32,
    dpi: u32,
    /// Space between the screen edge and the first (last) plate.
    edge: i32,
    /// Padding inside a plate.
    pad: i32,
    /// The smallest gap between the clock and its neighbours.
    gap: i32,
    /// Space between a plate and the top and bottom of the strip.
    plate_inset: i32,
}

impl Geo {
    fn new(i: &Inputs) -> Geo {
        Geo {
            strip_h: i.strip_h,
            dpi: i.dpi,
            edge: scale(EDGE, i.dpi),
            pad: scale(PAD_X, i.dpi),
            gap: scale(GROUP_GAP, i.dpi),
            plate_inset: plate_inset_y(i.strip_h, i.dpi),
        }
    }

    /// A design size at this DPI.
    fn s(&self, px: i32) -> i32 {
        scale(px, self.dpi)
    }

    /// The plate (hover and click area) of an item from `left` to `right`, inset above and below.
    fn plate(&self, left: i32, right: i32) -> Rect {
        Rect {
            left,
            top: self.plate_inset,
            right,
            bottom: self.strip_h - self.plate_inset,
        }
    }

    /// A square glyph box of `px` at `at`, centred vertically in the strip.
    fn glyph_box(&self, at: i32, px: i32) -> Rect {
        let top = (self.strip_h - px) / 2;
        Rect {
            left: at,
            top,
            right: at + px,
            bottom: top + px,
        }
    }

    /// The label of a measured line whose ink starts at `x`, centred vertically in the strip.
    fn label_at(&self, x: i32, p: &Placed, text: &str, style: TextStyle, opacity: f32) -> Label {
        Label {
            text: text.to_string(),
            style,
            origin: [
                (x - TEXT_PAD) as f32,
                ((self.strip_h - p.img[1]) / 2) as f32,
            ],
            opacity,
        }
    }
}

/// The logo's plate and glyph box; its click area goes into `areas`.
fn logo_boxes(g: &Geo, areas: &mut Vec<Area>) -> (Rect, Rect) {
    let logo_px = g.s(LOGO_PX);
    let logo_plate = g.plate(g.edge, g.edge + logo_px + 2 * g.pad);
    let logo = g.glyph_box(g.edge + g.pad, logo_px);
    areas.push(Area {
        item: Item::Logo,
        rect: logo_plate,
    });
    (logo_plate, logo)
}

/// Where the left text ends: before the clock, else before the right group, else at the edge of the window.
fn left_limit(
    i: &Inputs,
    g: &Geo,
    clock_plate: Option<Rect>,
    right_group: bool,
    right: i32,
) -> i32 {
    match clock_plate {
        Some(r) => r.left - g.gap,
        None if right_group => right - g.gap,
        None => i.window_w - g.edge,
    }
}

/// The right group's cursor: it starts at the screen edge and never goes below the clock (or the logo when there is no
/// clock).
fn right_cursor(i: &Inputs, g: &Geo, clock_plate: Option<Rect>, logo_plate: Rect) -> Cursor {
    Cursor {
        right: i.window_w - g.edge,
        floor: clock_plate.map_or(logo_plate.right, |r| r.right) + g.gap,
        open: true,
    }
}

/// Lays out the strip: the logo and the left text, the clock in the middle, the right group (status items, bell).
pub fn compose(i: &Inputs, measure: &dyn Measure) -> Frame {
    let st = styles(i.dpi);
    let g = Geo::new(i);
    let mut areas = Vec::new();

    // --- the logo, the left anchor -----------------------------------------------------------------------------------
    let (logo_plate, logo) = logo_boxes(&g, &mut areas);

    let (clock_plate, clock_label) = centre_clock(i, measure, &g, st.text, logo_plate, &mut areas);

    // --- the right group, from the edge inwards: bell, keyboard, battery, network, Bluetooth, volume, microphone, display,
    // stats, then the tray row ----------------------------------------------------------------------------------------
    // It never reaches the clock (or the logo when there is no clock): an item that does not fit, and every item after
    // it, is left out.
    let mut cur = right_cursor(i, &g, clock_plate, logo_plate);
    let status = status::items(i, measure, &g, st.text, &mut cur, &mut areas);
    let any_status = status.any();
    let StatusItems {
        bell,
        keyboard_text,
        battery,
        battery_text,
        network,
        bluetooth,
        volume,
        microphone,
        display,
        stats,
    } = status;
    let (
        TrayItems {
            chevron: tray,
            icons: tray_icons,
            more: tray_more,
            open: tray_open,
        },
        MediaPlaced {
            boxes: media,
            title: media_title,
            artist: media_artist,
        },
    ) = media::with_tray(i, measure, &g, st.text, &mut cur, &mut areas);
    let right_group = any_status || tray.is_some() || media.is_some();

    // --- the left text: name and title, cut before the clock (or the right group without one) ---------------------
    let limit = left_limit(i, &g, clock_plate, right_group, cur.right);
    let (name, title, app_island) =
        left_texts(i, measure, &g, &st, logo_plate.right, limit, &mut areas);

    areas.sort_by_key(|a| a.rect.left);
    Frame {
        logo,
        name,
        title,
        clock: clock_label,
        bell,
        volume,
        display,
        microphone,
        network,
        bluetooth,
        keyboard_text,
        stats,
        battery,
        battery_text,
        tray,
        app_island,
        tray_open,
        tray_icons,
        tray_more,
        media,
        media_title,
        media_artist,
        areas,
    }
}

#[cfg(test)]
mod tests;

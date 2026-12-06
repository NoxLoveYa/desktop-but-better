//! The content of the top bar as pure layout (docs/shell-design.md 6.4 and 12a, `visual-design.md` §2).
//!
//! The bar is the macOS menu bar: glyphs and text over the wallpaper (or over one glass strip, `top_bar.background`),
//! and a rounded translucent plate behind the item the pointer is on.
//!
//! ```text
//! [Windows] Finder  Documents - Projects…        Fri 4 Dec 21:42        [speaker] [network] [battery 83%] [bell]
//!   logo    name    title (70 %, ellipsis)      clock, centred on the bar   volume    network    battery    notification icon
//! ```
//!
//! The clock is centred on the bar. The status items (M3: the tray row, volume, network and battery) sit in the
//! right group with the bell at the far edge, in the order of `visual-design.md` 4 (tray row, volume, network, battery).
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
mod plates;
mod status;
mod tray;

pub use background::{background, background_shown, strip_line};
pub use plates::{has_plate, plate_reserve, plates};

use fit::{fit_texts, Cursor};
use plates::plate_inset_y;
use status::StatusItems;
use tray::TrayItems;

use super::tray_row::TrayRow;
use crate::bar::{scale, Rect};
use crate::battery;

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
    /// The Wi-Fi fan, Ethernet or the crossed fan: a click opens the network popover.
    Network,
    /// The battery and its percentage: a click opens the battery popover.
    Battery,
    /// The chevron at the left end of the tray row: a click shows or hides the icons (`top_bar.tray_expanded` of the bar's monitor), a right click
    /// opens the popover with all of them.
    Tray,
    /// Tray icon number `n` (in the order apps added them), drawn in the bar while the row is expanded.
    TrayIcon(u16),
    /// The "more" item at the right end of an expanded row that did not fit every icon: it opens the popover.
    TrayMore,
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
    /// The glyph the network item shows (`crate::network::glyph_for`); `None`: no network item (the setting is off, or
    /// the system's network service does not answer).
    pub network: Option<Glyph>,
    /// The battery glyph and percentage (`crate::battery::item_for`); `None`: no battery item (the setting is off, or
    /// the machine has no battery).
    pub battery: Option<battery::Item>,
    /// The tray row: `None` when `top_bar.tray` is off or no tray icon is visible, else whether it is expanded and how many
    /// icons there are.
    pub tray: Option<TrayRow>,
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
    /// The network glyph's box (a square), window pixels, and the glyph it shows.
    pub network: Option<(Rect, Glyph)>,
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
    /// Click and hover areas, left to right.
    pub areas: Vec<Area>,
}

impl Frame {
    /// The item under a point of the window, if any.
    pub fn item_at(&self, x: i32, y: i32) -> Option<Item> {
        self.areas
            .iter()
            .find(|a| x >= a.rect.left && x < a.rect.right && y >= a.rect.top && y < a.rect.bottom)
            .map(|a| a.item)
    }

    /// The plate of an item.
    pub fn area(&self, item: Item) -> Option<Rect> {
        self.areas.iter().find(|a| a.item == item).map(|a| a.rect)
    }
}

/// The name and the title the left group shows for a front app: both trimmed, control characters and runs of blanks
/// turned into one space; the title is left out when the setting is off, when it is empty or when it only repeats the
/// name (a window titled "Notepad" of the app "Notepad").
pub fn left_text(
    name: Option<&str>,
    title: Option<&str>,
    show_title: bool,
) -> (Option<String>, Option<String>) {
    fn tidy(s: &str) -> Option<String> {
        let words: Vec<&str> = s
            .split(|c: char| c.is_whitespace() || c.is_control())
            .filter(|w| !w.is_empty())
            .collect();
        (!words.is_empty()).then(|| words.join(" "))
    }
    let Some(name) = name.and_then(tidy) else {
        return (None, None);
    };
    let title = title
        .filter(|_| show_title)
        .and_then(tidy)
        .filter(|t| !t.eq_ignore_ascii_case(&name));
    (Some(name), title)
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

/// Lays out the strip: the logo and the left text, the clock in the middle, the right group (status items, bell).
pub fn compose(i: &Inputs, measure: &dyn Measure) -> Frame {
    let st = styles(i.dpi);
    let g = Geo::new(i);
    let mut areas = Vec::new();

    // --- the logo, the left anchor -----------------------------------------------------------------------------------
    let logo_px = g.s(LOGO_PX);
    let logo_plate = g.plate(g.edge, g.edge + logo_px + 2 * g.pad);
    let logo = g.glyph_box(g.edge + g.pad, logo_px);
    areas.push(Area {
        item: Item::Logo,
        rect: logo_plate,
    });

    let (clock_plate, clock_label) = centre_clock(i, measure, &g, st.text, logo_plate, &mut areas);

    // --- the right group, from the edge inwards: bell, battery, network, volume, then the tray row ---------------
    // It never reaches the clock (or the logo when there is no clock): an item that does not fit, and every item after
    // it, is left out.
    let floor = clock_plate.map_or(logo_plate.right, |r| r.right) + g.gap;
    let mut cur = Cursor {
        right: i.window_w - g.edge,
        floor,
        open: true,
    };
    let StatusItems {
        bell,
        battery,
        battery_text,
        network,
        volume,
    } = status::items(i, measure, &g, st.text, &mut cur, &mut areas);
    let TrayItems {
        chevron: tray,
        icons: tray_icons,
        more: tray_more,
        open: tray_open,
    } = tray::items(i, &g, &mut cur, &mut areas);
    let right_group = bell.is_some()
        || tray.is_some()
        || volume.is_some()
        || network.is_some()
        || battery.is_some();

    // --- the left text: name and title, cut before the clock (or the right group without one) ---------------------
    let limit = match clock_plate {
        Some(r) => r.left - g.gap,
        None if right_group => cur.right - g.gap,
        None => i.window_w - g.edge,
    };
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
        network,
        battery,
        battery_text,
        tray,
        app_island,
        tray_open,
        tray_icons,
        tray_more,
        areas,
    }
}

/// The clock, centred on the bar; left out when the logo would crowd it. Returns its plate and its label.
fn centre_clock(
    i: &Inputs,
    measure: &dyn Measure,
    g: &Geo,
    text_style: TextStyle,
    logo_plate: Rect,
    areas: &mut Vec<Area>,
) -> (Option<Rect>, Option<Label>) {
    // The plate has the width of the text with every digit as wide as the widest one, and the text starts at its left
    // edge: the plate (and its click area) stays put as the time changes.
    let clock_text = place(measure, &i.clock, text_style);
    let clock_plate = clock_text.as_ref().and_then(|c| {
        let w = reserved_ink_w(measure, &i.clock, text_style).max(c.ink_w) + 2 * g.pad;
        let left = (i.window_w - w) / 2;
        (left >= logo_plate.right + g.gap && left + w <= i.window_w - g.edge)
            .then(|| g.plate(left, left + w))
    });
    let clock_label = clock_text.as_ref().zip(clock_plate).map(|(c, r)| {
        areas.push(Area {
            item: Item::Clock,
            rect: r,
        });
        g.label_at(r.left + g.pad, c, &i.clock, text_style, 1.0)
    });
    (clock_plate, clock_label)
}

/// The app name and the window title after the logo, fitted into what is left before `limit`. Returns the labels and
/// the app's island (its plate widened to the title).
fn left_texts(
    i: &Inputs,
    measure: &dyn Measure,
    g: &Geo,
    st: &Styles,
    logo_right: i32,
    limit: i32,
    areas: &mut Vec<Area>,
) -> (Option<Label>, Option<Label>, Option<Rect>) {
    let pad = g.pad;
    // Ink of the name starts one padding after the logo's plate; the text ends one padding before the limit.
    let name_x = logo_right + pad;
    let room = (limit - pad - name_x).max(0) + 2 * pad;
    let (name_text, title_text) = fit_texts(
        measure,
        i.name.as_deref(),
        i.title.as_deref(),
        st.name,
        st.text,
        room,
        2 * pad,
        g.s(MIN_NAME),
        g.s(MIN_TITLE),
    );
    let mut x = name_x;
    let mut app_island = None;
    let name = name_text.map(|(text, p, style)| {
        let rect = g.plate(x - pad, x + p.ink_w + pad);
        areas.push(Area {
            item: Item::AppName,
            rect,
        });
        app_island = Some(rect);
        let l = g.label_at(x, &p, &text, style, 1.0);
        x += p.ink_w + 2 * pad;
        l
    });
    let title = title_text.map(|(text, p, style)| {
        // The island reaches one padding past the title's ink.
        app_island = app_island.map(|r| Rect {
            right: x + p.ink_w + pad,
            ..r
        });
        g.label_at(x, &p, &text, style, super::style::TITLE_OPACITY)
    });
    (name, title, app_island)
}
#[cfg(test)]
mod tests;

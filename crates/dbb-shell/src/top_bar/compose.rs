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

use dbb_config::ItemBackground;
use dbb_win::{glyph::Glyph, text::TextStyle};

use super::tray_row::{self, TrayRow};
use crate::bar::{scale, Piece, Rect};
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

/// The glass strip behind the bar's content (`top_bar.background`): the whole window, edge to edge, square. It is a flat
/// piece (`GlassWindow::set_glass_flat`): the body of the glass with no rim, glow, dark line or shadow, so it needs no
/// room around it; the one line at its bottom is a quad the bar draws itself ([`strip_line`]).
///
/// `None` while `on` is false (see [`background_shown`]): no piece means no glass window resources and no refraction
/// source.
pub fn background(on: bool, window_w: i32, strip_h: i32) -> Option<Piece> {
    on.then(|| Piece {
        rect: Rect {
            left: 0,
            top: 0,
            right: window_w.max(0),
            bottom: strip_h.max(0),
        },
        radius: 0,
    })
}

/// The bottom outline of the strip: a line of one physical pixel along the window's bottom edge, full width, at every
/// scale (a hairline, not a border that grows with the bar).
pub fn strip_line(window_w: i32, strip_h: i32) -> Rect {
    let bottom = strip_h.max(0);
    Rect {
        left: 0,
        top: (bottom - 1).max(0),
        right: window_w.max(0),
        bottom,
    }
}

/// Whether the glass of the bar's pieces exists: the setting `on` and the opacity above 0 %. At 0 % there is nothing to
/// see, and a piece would still cost a sprite (in refraction a source, a blur and readbacks) or, with transparency off
/// or high contrast (opacity forced to 1), a solid band.
pub fn background_shown(background: bool, opacity_pct: u32) -> bool {
    background && opacity_pct > 0
}

/// Whether `item` has its own plate (`top_bar.item_background.*`). `tray` is the chevron's plate only.
pub fn has_plate(b: &ItemBackground, item: Item) -> bool {
    match item {
        Item::Logo => b.windows,
        Item::AppName => b.app,
        Item::Clock => b.clock,
        Item::Bell => b.bell,
        Item::Volume => b.volume,
        Item::Network => b.network,
        Item::Battery => b.battery,
        Item::Tray => b.tray,
        // The inline icons and the "more" item get the hover plate only, no glass plate.
        Item::TrayIcon(_) | Item::TrayMore => false,
    }
}

/// The space between a plate and the top and bottom of the strip, in window pixels.
fn plate_inset_y(strip_h: i32, dpi: u32) -> i32 {
    scale(PLATE_INSET_Y, dpi).min(strip_h / 4)
}

/// How far a glass plate is drawn in from each side of its hover plate, so that neighbouring plates (the hover plates
/// touch: volume, network, battery, bell; the logo and the app) read as separate pills with a gap of twice this between
/// them. Half the padding inside a plate (3 px at 100 %).
fn plate_gap_inset(dpi: u32) -> i32 {
    (scale(PAD_X, dpi) / 2).max(1)
}

/// The glass plates behind the elements that have one and are on the bar now, left to right: the hover plate's rectangle
/// (the same inset above and below and the same pill radius), drawn in by [`plate_gap_inset`] on both sides so that two
/// plates never touch; always visible. The app's plate also wraps the window title. Pieces keep [`PLATE_GLASS_ROOM`] to
/// the top and bottom of the window so that their overlay fits. `strip_h`: the window's height.
pub fn plates(frame: &Frame, b: &ItemBackground, strip_h: i32, dpi: u32) -> Vec<(Item, Piece)> {
    let gap = plate_gap_inset(dpi);
    frame
        .areas
        .iter()
        .filter(|a| has_plate(b, a.item))
        .map(|a| {
            let r = if a.item == Item::AppName {
                frame.app_island.unwrap_or(a.rect)
            } else {
                a.rect
            };
            let (top, bottom) = (
                r.top.max(PLATE_GLASS_ROOM),
                r.bottom.min(strip_h - PLATE_GLASS_ROOM),
            );
            // A plate too narrow to draw in keeps its full width.
            let gap = if r.width() > 2 * gap + 1 { gap } else { 0 };
            let rect = Rect {
                left: r.left + gap,
                right: r.right - gap,
                top,
                bottom: bottom.max(top),
            };
            (
                a.item,
                Piece {
                    rect,
                    radius: rect.height() / 2,
                },
            )
        })
        .collect()
}

/// The glass the top bar keeps its refraction source for while none of its plates is on the bar (the app plate with no
/// window in front): a plate of the tallest height a plate has, wide enough that its shorter side is that height. Its
/// blur then sizes the source's region the same as every plate does, so a plate that comes and goes never resizes it.
pub fn plate_reserve(strip_h: i32, dpi: u32) -> Piece {
    let inset = plate_inset_y(strip_h, dpi).max(PLATE_GLASS_ROOM);
    let h = (strip_h - 2 * inset).max(1);
    Piece {
        rect: Rect {
            left: 0,
            top: inset,
            right: 4 * h,
            bottom: inset + h,
        },
        radius: h / 2,
    }
}

/// Lays out the strip: the logo and the left text, the clock in the middle, the right group (status items, bell).
pub fn compose(i: &Inputs, measure: &dyn Measure) -> Frame {
    let s = |px: i32| scale(px, i.dpi);
    let Styles {
        name: name_style,
        text: text_style,
    } = styles(i.dpi);
    let (edge, pad) = (s(EDGE), s(PAD_X));
    let (logo_px, bell_px, volume_px, network_px, battery_px, tray_px, tray_icon_px) = (
        s(LOGO_PX),
        s(BELL_PX),
        s(VOLUME_PX),
        s(NETWORK_PX),
        s(BATTERY_PX),
        s(TRAY_PX),
        s(TRAY_ICON_PX),
    );
    let plate_inset = plate_inset_y(i.strip_h, i.dpi);
    let plate = |left: i32, right: i32| Rect {
        left,
        top: plate_inset,
        right,
        bottom: i.strip_h - plate_inset,
    };
    let glyph_box = |at: i32, px: i32| {
        let top = (i.strip_h - px) / 2;
        Rect {
            left: at,
            top,
            right: at + px,
            bottom: top + px,
        }
    };
    let label_at = |x: i32, p: &Placed, text: &str, style: TextStyle, opacity: f32| Label {
        text: text.to_string(),
        style,
        origin: [(x - TEXT_PAD) as f32, ((i.strip_h - p.img[1]) / 2) as f32],
        opacity,
    };
    let mut areas = Vec::new();
    let gap = s(GROUP_GAP);

    // --- the logo, the left anchor -----------------------------------------------------------------------------------
    let logo_plate = plate(edge, edge + logo_px + 2 * pad);
    let logo = glyph_box(edge + pad, logo_px);
    areas.push(Area {
        item: Item::Logo,
        rect: logo_plate,
    });

    // --- the clock, centred on the bar; left out when the logo would crowd it ---------------------------------------
    // The plate has the width of the text with every digit as wide as the widest one, and the text starts at its left
    // edge: the plate (and its click area) stays put as the time changes.
    let clock_text = place(measure, &i.clock, text_style);
    let clock_plate = clock_text.as_ref().and_then(|c| {
        let w = reserved_ink_w(measure, &i.clock, text_style).max(c.ink_w) + 2 * pad;
        let left = (i.window_w - w) / 2;
        (left >= logo_plate.right + gap && left + w <= i.window_w - edge)
            .then(|| plate(left, left + w))
    });
    let clock_label = clock_text.as_ref().zip(clock_plate).map(|(c, r)| {
        areas.push(Area {
            item: Item::Clock,
            rect: r,
        });
        label_at(r.left + pad, c, &i.clock, text_style, 1.0)
    });

    // --- the right group, from the edge inwards: bell, battery, network, volume -----------------------------------
    // It never reaches the clock (or the logo when there is no clock): an item that does not fit, and every item after
    // it, is left out.
    let floor = clock_plate.map_or(logo_plate.right, |r| r.right) + gap;
    let mut cur = Cursor {
        right: i.window_w - edge,
        floor,
        open: true,
    };
    let bell = i
        .bell
        .then(|| cur.take(bell_px + 2 * pad))
        .flatten()
        .map(|left| {
            areas.push(Area {
                item: Item::Bell,
                rect: plate(left, left + bell_px + 2 * pad),
            });
            glyph_box(left + pad, bell_px)
        });
    let mut battery_text = None;
    let battery = i.battery.as_ref().and_then(|b| {
        // The percentage is part of the item: its plate wraps the glyph and the text. Without a measurable text the
        // item is the glyph alone.
        let text = place(measure, &b.text, text_style);
        let text_w = text.as_ref().map_or(0, |p| p.ink_w + s(BATTERY_GAP));
        let width = battery_px + text_w + 2 * pad;
        let left = cur.take(width)?;
        areas.push(Area {
            item: Item::Battery,
            rect: plate(left, left + width),
        });
        if let Some(p) = &text {
            battery_text = Some(label_at(
                left + pad + battery_px + s(BATTERY_GAP),
                p,
                &b.text,
                text_style,
                1.0,
            ));
        }
        Some((glyph_box(left + pad, battery_px), b.glyph))
    });
    let network = i.network.and_then(|glyph| {
        let width = network_px + 2 * pad;
        let left = cur.take(width)?;
        areas.push(Area {
            item: Item::Network,
            rect: plate(left, left + width),
        });
        Some((glyph_box(left + pad, network_px), glyph))
    });
    let volume = i.volume.and_then(|glyph| {
        let width = volume_px + 2 * pad;
        let left = cur.take(width)?;
        areas.push(Area {
            item: Item::Volume,
            rect: plate(left, left + width),
        });
        Some((glyph_box(left + pad, volume_px), glyph))
    });
    // The tray row sits left of the speaker. The chevron is its innermost item and stays where it is whether the row is
    // collapsed or expanded (the pointer is on it when it is clicked); the icons grow to its left, in order, then "more" when
    // they did not all fit, next to the chevron (docs/visual-design.md 4). The row takes what the group has left; with a clock
    // that is room between the clock and the speaker, so the left text is not touched; without one the text is cut by what the
    // row took (below).
    let (chevron_w, icon_w) = (tray_px + 2 * pad, tray_icon_px + 2 * pad);
    let (mut tray, mut tray_icons, mut tray_more) = (None, Vec::new(), None);
    let tray_open = i.tray.is_some_and(|t| t.expanded);
    if let Some(TrayRow { expanded, icons }) = i.tray {
        let fit = tray_row::fit(cur.room(), chevron_w, icon_w, chevron_w, icons, expanded);
        if let Some(chevron_left) = fit.and_then(|_| cur.take(chevron_w)) {
            let f = fit.unwrap_or(tray_row::Fit {
                shown: 0,
                more: false,
            });
            areas.push(Area {
                item: Item::Tray,
                rect: plate(chevron_left, chevron_left + chevron_w),
            });
            tray = Some(glyph_box(chevron_left + pad, tray_px));
            // `fit` counted the room of all three: these takes succeed.
            let more_left = f.more.then(|| cur.take(chevron_w)).flatten();
            if let Some(at) = more_left {
                areas.push(Area {
                    item: Item::TrayMore,
                    rect: plate(at, at + chevron_w),
                });
                tray_more = Some(glyph_box(at + pad, tray_px));
            }
            if let Some(first) = (f.shown > 0)
                .then(|| cur.take(f.shown as i32 * icon_w))
                .flatten()
            {
                for n in 0..f.shown {
                    let at = first + n as i32 * icon_w;
                    areas.push(Area {
                        item: Item::TrayIcon(n as u16),
                        rect: plate(at, at + icon_w),
                    });
                    tray_icons.push(glyph_box(at + pad, tray_icon_px));
                }
            }
        }
    }
    let right_group = bell.is_some()
        || tray.is_some()
        || volume.is_some()
        || network.is_some()
        || battery.is_some();

    // --- the left text: name and title, cut before the clock (or the right group without one) ---------------------
    let limit = match clock_plate {
        Some(r) => r.left - gap,
        None if right_group => cur.right - gap,
        None => i.window_w - edge,
    };

    // Ink of the name starts one padding after the logo's plate; the text ends one padding before the limit.
    let name_x = logo_plate.right + pad;
    let room = (limit - pad - name_x).max(0) + 2 * pad;
    let (name_text, title_text) = fit_texts(
        measure,
        i.name.as_deref(),
        i.title.as_deref(),
        name_style,
        text_style,
        room,
        2 * pad,
        s(MIN_NAME),
        s(MIN_TITLE),
    );
    let mut x = name_x;
    let mut app_island = None;
    let name = name_text.map(|(text, p, style)| {
        let rect = plate(x - pad, x + p.ink_w + pad);
        areas.push(Area {
            item: Item::AppName,
            rect,
        });
        app_island = Some(rect);
        let l = label_at(x, &p, &text, style, 1.0);
        x += p.ink_w + 2 * pad;
        l
    });
    let title = title_text.map(|(text, p, style)| {
        // The island reaches one padding past the title's ink.
        app_island = app_island.map(|r| Rect {
            right: x + p.ink_w + pad,
            ..r
        });
        label_at(x, &p, &text, style, super::style::TITLE_OPACITY)
    });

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

/// The right group's edge as it fills from the screen edge inwards: it never goes below `floor` (the clock, or the logo when
/// there is no clock), and the first item that does not fit closes it, so nothing after it is placed.
struct Cursor {
    right: i32,
    floor: i32,
    open: bool,
}

impl Cursor {
    /// The left edge of an item `width` wide put next to what is placed, or `None` when it does not fit.
    fn take(&mut self, width: i32) -> Option<i32> {
        if !self.open || self.right - width < self.floor {
            self.open = false;
            return None;
        }
        self.right -= width;
        Some(self.right)
    }

    /// The room left (0 once an item did not fit).
    fn room(&self) -> i32 {
        if self.open {
            (self.right - self.floor).max(0)
        } else {
            0
        }
    }
}

/// A fitted text: the text, its measure at the width it gets, and the style that cuts it.
type Fitted = Option<(String, Placed, TextStyle)>;

/// Decides what the left group shows in `room` pixels after the logo: both texts whole, the title cut (or dropped
/// when too little is left), or the name cut (or dropped).
#[allow(clippy::too_many_arguments)]
fn fit_texts(
    measure: &dyn Measure,
    name: Option<&str>,
    title: Option<&str>,
    name_style: TextStyle,
    title_style: TextStyle,
    room: i32,
    gap: i32,
    min_name: i32,
    min_title: i32,
) -> (Fitted, Fitted) {
    let Some(name) = name else {
        return (None, None);
    };
    let after_gap = room - gap;
    if after_gap <= 0 {
        return (None, None);
    }
    let Some(whole) = place(measure, name, name_style) else {
        return (None, None);
    };
    let fitted = |text: &str, p: Placed, style: TextStyle| Some((text.to_string(), p, style));

    if whole.ink_w > after_gap {
        // The name alone is too long: cut it and show no title.
        if after_gap < min_name {
            return (None, None);
        }
        let style = cut(name_style, after_gap);
        return (
            place(measure, name, style).and_then(|p| fitted(name, p, style)),
            None,
        );
    }
    let name_whole = fitted(name, whole, name_style);

    let Some((title, p)) = title.and_then(|t| place(measure, t, title_style).map(|p| (t, p)))
    else {
        return (name_whole, None);
    };
    let left = after_gap - whole.ink_w;
    if p.ink_w + gap <= left {
        return (name_whole, fitted(title, p, title_style));
    }
    let budget = left - gap;
    if budget < min_title {
        return (name_whole, None);
    }
    let style = cut(title_style, budget);
    let cut_title = place(measure, title, style).and_then(|p| fitted(title, p, style));
    (name_whole, cut_title)
}

#[cfg(test)]
mod tests;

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
mod tests {
    use super::*;
    use dbb_win::text::Weight;

    /// 7 px per character, an ellipsis is one character, images are 4 px wider and 21 tall.
    struct Fake;

    impl Measure for Fake {
        fn image(&self, text: &str, style: TextStyle) -> Option<[i32; 2]> {
            let n = text.chars().count() as i32;
            if n == 0 {
                return None;
            }
            let mut ink = 7 * n;
            if let Some(m) = style.max_width {
                let budget = m as i32 - 2 * TEXT_PAD;
                if ink > budget {
                    if budget < 7 {
                        return None;
                    }
                    ink = budget / 7 * 7;
                }
            }
            Some([ink + 2 * TEXT_PAD, 21])
        }
    }

    fn inputs() -> Inputs {
        Inputs {
            window_w: 1920,
            strip_h: 37,
            dpi: 96,
            name: Some("Finder".into()),
            title: Some("Documents".into()),
            clock: "Fri 4 Dec 21:42".into(),
            bell: true,
            volume: None,
            network: None,
            battery: None,
            tray: None,
        }
    }

    /// The tray row with `icons` icons, collapsed or expanded.
    fn row(icons: usize, expanded: bool) -> Option<TrayRow> {
        Some(TrayRow { expanded, icons })
    }

    fn battery_item(text: &str) -> Option<battery::Item> {
        Some(battery::Item {
            glyph: Glyph::Battery4,
            text: text.into(),
        })
    }

    fn frame(i: &Inputs) -> Frame {
        compose(i, &Fake)
    }

    #[test]
    fn the_left_group_runs_logo_name_title_from_the_edge() {
        let f = frame(&inputs());
        // Logo: plate 8..8+18+14 = 8..40, glyph 18 wide centred in it.
        assert_eq!(
            f.area(Item::Logo).unwrap(),
            Rect {
                left: 8,
                top: 2,
                right: 40,
                bottom: 35
            }
        );
        assert_eq!(
            f.logo,
            Rect {
                left: 15,
                top: 9,
                right: 33,
                bottom: 27
            }
        );
        // Name ink starts a padding after the plate; its own plate wraps it with the same padding.
        let (n, t) = (f.name.as_ref().unwrap(), f.title.as_ref().unwrap());
        assert_eq!(n.origin[0], 40.0 + 7.0 - 2.0);
        assert_eq!(
            f.area(Item::AppName).unwrap(),
            Rect {
                left: 40,
                top: 2,
                right: 40 + 14 + 42,
                bottom: 35
            }
        );
        // The title follows the name by two paddings of ink, and carries the title opacity.
        assert_eq!(t.origin[0], 40.0 + 7.0 + 42.0 + 14.0 - 2.0);
        assert_eq!(t.opacity, super::super::style::TITLE_OPACITY);
        assert!(t.style.max_width.is_none(), "a title that fits is not cut");
        // Text is centred vertically in the strip: (37 - 21) / 2.
        assert_eq!(n.origin[1], 8.0);
    }

    /// Ink end of a label whose text is cut to its style's width.
    fn ink_end(l: &Label) -> i32 {
        l.origin[0] as i32 + Fake.image(&l.text, l.style).unwrap()[0] - TEXT_PAD
    }

    fn all_on() -> Inputs {
        Inputs {
            volume: Some(Glyph::Speaker2),
            network: Some(Glyph::Wifi3),
            battery: battery_item("83%"),
            ..inputs()
        }
    }

    #[test]
    fn the_clock_is_centred_on_the_bar_and_the_bell_is_at_the_far_edge() {
        let f = frame(&inputs());
        let (bell_plate, clock_plate) = (f.area(Item::Bell).unwrap(), f.area(Item::Clock).unwrap());
        // Bell: 16 + 2 * 7 wide, its right edge 8 from the window's.
        assert_eq!(
            bell_plate,
            Rect {
                left: 1920 - 8 - 30,
                top: 2,
                right: 1920 - 8,
                bottom: 35
            }
        );
        let bell = f.bell.unwrap();
        assert_eq!((bell.width(), bell.height()), (16, 16));
        assert_eq!(bell.left, bell_plate.left + 7);
        // Clock: 15 chars * 7 + 14 wide, centred: (1920 - 119) / 2.
        assert_eq!(
            clock_plate,
            Rect {
                left: 900,
                top: 2,
                right: 1019,
                bottom: 35
            }
        );
        assert_eq!(
            f.clock.unwrap().origin[0],
            (clock_plate.left + 7 - 2) as f32
        );
        // An odd window width rounds the plate down.
        let odd = frame(&Inputs {
            window_w: 1921,
            ..inputs()
        });
        assert_eq!(odd.area(Item::Clock).unwrap().left, 901);
    }

    #[test]
    fn the_clock_stays_centred_whatever_is_on_the_right() {
        for (window_w, dpi) in [(1920, 96), (1366, 96), (2560, 144), (3840, 192)] {
            for mask in 0..16u8 {
                let i = Inputs {
                    window_w,
                    dpi,
                    strip_h: scale(37, dpi),
                    bell: mask & 1 != 0,
                    volume: (mask & 2 != 0).then_some(Glyph::Speaker1),
                    network: (mask & 4 != 0).then_some(Glyph::Wifi2),
                    battery: if mask & 8 != 0 {
                        battery_item("5%")
                    } else {
                        None
                    },
                    ..inputs()
                };
                let f = frame(&i);
                let c = f.area(Item::Clock).expect("room for the clock");
                assert!(
                    (c.left + c.right - window_w).abs() <= 1,
                    "{window_w}@{dpi} mask {mask}: {c:?}"
                );
                for item in [Item::Bell, Item::Volume, Item::Network, Item::Battery] {
                    let wanted = match item {
                        Item::Bell => i.bell,
                        Item::Volume => i.volume.is_some(),
                        Item::Network => i.network.is_some(),
                        _ => i.battery.is_some(),
                    };
                    let a = f.area(item);
                    assert_eq!(
                        a.is_some(),
                        wanted,
                        "{window_w}@{dpi} mask {mask}: {item:?}"
                    );
                    if let Some(a) = a {
                        assert!(
                            a.left >= c.right + scale(GROUP_GAP, dpi),
                            "{item:?} is right of the clock"
                        );
                    }
                }
                for w in f.areas.windows(2) {
                    assert!(w[0].rect.right <= w[1].rect.left, "plates overlap: {w:?}");
                }
            }
        }
    }

    #[test]
    fn the_status_items_and_the_bell_run_volume_network_battery_bell() {
        let f = frame(&all_on());
        let (bell, battery, network, volume) = (
            f.area(Item::Bell).unwrap(),
            f.area(Item::Battery).unwrap(),
            f.area(Item::Network).unwrap(),
            f.area(Item::Volume).unwrap(),
        );
        // The bell at the far edge, then the battery (20 + 2 + 21 + 2 * 7), the network (18 + 14) and the speaker.
        assert_eq!(bell.right, 1920 - 8);
        assert_eq!(
            battery,
            Rect {
                left: bell.left - 57,
                top: 2,
                right: bell.left,
                bottom: 35
            }
        );
        assert_eq!(
            network,
            Rect {
                left: battery.left - 32,
                top: 2,
                right: battery.left,
                bottom: 35
            }
        );
        assert_eq!(
            volume,
            Rect {
                left: network.left - 32,
                top: 2,
                right: network.left,
                bottom: 35
            }
        );
        let items: Vec<_> = f.areas.iter().map(|a| a.item).collect();
        assert_eq!(
            items,
            [
                Item::Logo,
                Item::AppName,
                Item::Clock,
                Item::Volume,
                Item::Network,
                Item::Battery,
                Item::Bell
            ]
        );
        let (glyph_box, glyph) = f.volume.unwrap();
        assert_eq!(glyph, Glyph::Speaker2);
        assert_eq!((glyph_box.width(), glyph_box.height()), (18, 18));
        assert_eq!(glyph_box.left, volume.left + 7);
        let (glyph_box, glyph) = f.network.unwrap();
        assert_eq!(
            (glyph, glyph_box.width(), glyph_box.left),
            (Glyph::Wifi3, 18, network.left + 7)
        );
        // The status items move neither the clock nor the bell.
        let without = frame(&inputs());
        assert_eq!(f.area(Item::Clock), without.area(Item::Clock));
        assert_eq!(f.area(Item::Bell), without.area(Item::Bell));
        assert!(
            without.volume.is_none()
                && without.network.is_none()
                && without.area(Item::Volume).is_none()
        );
        // Each alone sits next to the bell.
        let alone = frame(&Inputs {
            network: Some(Glyph::Ethernet),
            ..inputs()
        });
        assert_eq!(
            alone.area(Item::Network).unwrap().right,
            alone.area(Item::Bell).unwrap().left
        );
    }

    #[test]
    fn the_title_is_cut_before_the_clock_not_before_the_status_items() {
        let long = "x".repeat(1000);
        let f = frame(&Inputs {
            title: Some(long),
            ..all_on()
        });
        let title = f.title.as_ref().expect("a title with room is shown");
        assert!(title.style.max_width.is_some());
        assert!(ink_end(title) + PAD_X + GROUP_GAP <= f.area(Item::Clock).unwrap().left);
        // The right group is not what it stays clear of: the text may not reach it either way.
        assert!(ink_end(title) < f.area(Item::Volume).unwrap().left);
    }

    #[test]
    fn the_battery_item_wraps_the_glyph_and_the_text() {
        let f = frame(&all_on());
        let battery = f.area(Item::Battery).unwrap();
        let (glyph_box, glyph) = f.battery.unwrap();
        assert_eq!(glyph, Glyph::Battery4);
        assert_eq!((glyph_box.width(), glyph_box.height()), (20, 20));
        assert_eq!(
            (glyph_box.left, glyph_box.top),
            (battery.left + 7, (37 - 20) / 2)
        );
        // The percentage follows the glyph box by the gap; text is centred vertically like the clock's.
        let text = f.battery_text.as_ref().unwrap();
        assert_eq!(text.text, "83%");
        assert_eq!(
            text.origin,
            [(glyph_box.right + BATTERY_GAP - TEXT_PAD) as f32, 8.0]
        );
        assert_eq!(text.opacity, 1.0);
        // The ink of the text ends one padding before the plate's end.
        assert_eq!(text.origin[0] as i32 + TEXT_PAD + 21 + PAD_X, battery.right);
        // The battery item moves neither the clock nor the bell.
        let without = frame(&Inputs {
            volume: Some(Glyph::Speaker2),
            network: Some(Glyph::Wifi3),
            ..inputs()
        });
        assert_eq!(f.area(Item::Clock), without.area(Item::Clock));
        assert_eq!(f.area(Item::Bell), without.area(Item::Bell));
        assert!(
            without.battery.is_none()
                && without.battery_text.is_none()
                && without.area(Item::Battery).is_none()
        );
    }

    #[test]
    fn the_battery_item_alone_takes_the_far_edge_and_a_wider_text_widens_its_plate() {
        let f = frame(&Inputs {
            battery: battery_item("100%"),
            bell: false,
            clock: String::new(),
            ..inputs()
        });
        assert!(f.clock.is_none());
        let plate = f.area(Item::Battery).unwrap();
        assert_eq!(plate.right, 1920 - 8);
        assert_eq!(plate.width(), 20 + 2 + 28 + 14, "four characters");
        // 100 % is wider than 9 %: the item grows to the left only.
        let nine = frame(&Inputs {
            battery: battery_item("9%"),
            bell: false,
            clock: String::new(),
            ..inputs()
        });
        assert_eq!(nine.area(Item::Battery).unwrap().width(), 20 + 2 + 14 + 14);
        assert_eq!(nine.area(Item::Battery).unwrap().right, plate.right);
    }

    #[test]
    fn a_text_that_cannot_be_measured_leaves_the_glyph_alone_in_its_plate() {
        struct NoText;
        impl Measure for NoText {
            fn image(&self, _: &str, _: TextStyle) -> Option<[i32; 2]> {
                None
            }
        }
        let f = compose(
            &Inputs {
                battery: battery_item("83%"),
                ..inputs()
            },
            &NoText,
        );
        assert!(f.battery_text.is_none());
        let plate = f.area(Item::Battery).expect("the glyph stays");
        assert_eq!(plate.width(), 20 + 14);
        assert_eq!(f.battery.unwrap().0.left, plate.left + 7);
    }

    #[test]
    fn the_battery_item_scales_with_the_monitor() {
        let one = frame(&Inputs {
            battery: battery_item("83%"),
            ..inputs()
        });
        let two = frame(&Inputs {
            dpi: 192,
            strip_h: scale(37, 192),
            window_w: 3840,
            battery: battery_item("83%"),
            ..inputs()
        });
        assert_eq!(
            two.battery.unwrap().0.width(),
            2 * one.battery.unwrap().0.width()
        );
        // The Fake text does not scale: only the glyph, the gap and the paddings double.
        assert_eq!(
            two.area(Item::Battery).unwrap().width(),
            2 * (20 + 2 + 14) + 21
        );
    }

    #[test]
    fn the_tray_chevron_is_the_innermost_item_left_of_the_speaker() {
        let f = frame(&Inputs {
            tray: row(3, false),
            ..all_on()
        });
        let (tray, volume) = (f.area(Item::Tray).unwrap(), f.area(Item::Volume).unwrap());
        assert_eq!(
            tray,
            Rect {
                left: volume.left - 30,
                top: 2,
                right: volume.left,
                bottom: 35
            },
            "16 + 2 * 7 wide, touching the speaker's plate"
        );
        let items: Vec<_> = f.areas.iter().map(|a| a.item).collect();
        assert_eq!(
            items,
            [
                Item::Logo,
                Item::AppName,
                Item::Clock,
                Item::Tray,
                Item::Volume,
                Item::Network,
                Item::Battery,
                Item::Bell
            ]
        );
        let glyph_box = f.tray.unwrap();
        assert_eq!(
            (
                glyph_box.width(),
                glyph_box.height(),
                glyph_box.left,
                glyph_box.top
            ),
            (16, 16, tray.left + 7, (37 - 16) / 2)
        );
        // The chevron moves neither the clock, nor the bell, nor the other status items.
        let without = frame(&all_on());
        assert!(without.tray.is_none() && without.area(Item::Tray).is_none());
        for item in [
            Item::Clock,
            Item::Bell,
            Item::Volume,
            Item::Network,
            Item::Battery,
        ] {
            assert_eq!(f.area(item), without.area(item), "{item:?}");
        }
        // Alone, it takes the far edge.
        let alone = frame(&Inputs {
            tray: row(3, false),
            bell: false,
            clock: String::new(),
            ..inputs()
        });
        assert_eq!(alone.area(Item::Tray).unwrap().right, 1920 - 8);
        // It scales with the monitor.
        let big = frame(&Inputs {
            tray: row(3, false),
            dpi: 192,
            strip_h: scale(37, 192),
            window_w: 3840,
            ..inputs()
        });
        assert_eq!(big.tray.unwrap().width(), 32);
    }

    #[test]
    fn collapsed_the_row_is_the_chevron_alone_pointing_left_and_expanded_it_points_right_with_the_icons_before_it(
    ) {
        let collapsed = frame(&Inputs {
            tray: row(3, false),
            ..all_on()
        });
        assert!(
            !collapsed.tray_open,
            "collapsed: the chevron says \"show\", it points left"
        );
        assert!(collapsed.tray_icons.is_empty() && collapsed.tray_more.is_none());
        assert!(collapsed
            .areas
            .iter()
            .all(|a| !matches!(a.item, Item::TrayIcon(_) | Item::TrayMore)));

        let open = frame(&Inputs {
            tray: row(3, true),
            ..all_on()
        });
        assert!(
            open.tray_open,
            "expanded: the chevron says \"hide\", it points right"
        );
        assert_eq!(open.tray_icons.len(), 3);
        assert!(open.tray_more.is_none());
        let items: Vec<_> = open.areas.iter().map(|a| a.item).collect();
        assert_eq!(
            items,
            [
                Item::Logo,
                Item::AppName,
                Item::Clock,
                Item::TrayIcon(0),
                Item::TrayIcon(1),
                Item::TrayIcon(2),
                Item::Tray,
                Item::Volume,
                Item::Network,
                Item::Battery,
                Item::Bell
            ]
        );
        // Each icon has the status items' glyph size (18) in a plate of 18 + 2 * 7, and the plates touch: icons in order, the
        // chevron, the speaker.
        let (volume, chevron) = (
            open.area(Item::Volume).unwrap(),
            open.area(Item::Tray).unwrap(),
        );
        assert_eq!(
            chevron.right, volume.left,
            "the chevron touches the speaker's plate"
        );
        let mut at = open.area(Item::TrayIcon(0)).unwrap().left;
        for n in 0..3u16 {
            let plate = open.area(Item::TrayIcon(n)).unwrap();
            assert_eq!((plate.left, plate.width()), (at, 32), "icon {n}");
            let pic = open.tray_icons[n as usize];
            assert_eq!(
                (pic.width(), pic.height(), pic.left, pic.top),
                (18, 18, plate.left + 7, (37 - 18) / 2),
                "icon {n}"
            );
            at = plate.right;
        }
        assert_eq!(
            at, chevron.left,
            "the last icon touches the chevron's plate"
        );
        // The row moves nothing else: the clock and the other items are where they were.
        for item in [
            Item::Clock,
            Item::Bell,
            Item::Volume,
            Item::Network,
            Item::Battery,
        ] {
            assert_eq!(open.area(item), collapsed.area(item), "{item:?}");
        }
        // Without a tray row there is no chevron either.
        let none = frame(&all_on());
        assert!(none.tray.is_none() && none.tray_icons.is_empty() && !none.tray_open);
    }

    #[test]
    fn the_chevron_stays_put_when_the_row_opens_and_closes() {
        for icons in [1, 3, 8] {
            let collapsed = frame(&Inputs {
                tray: row(icons, false),
                ..all_on()
            });
            let open = frame(&Inputs {
                tray: row(icons, true),
                ..all_on()
            });
            assert_eq!(
                collapsed.area(Item::Tray),
                open.area(Item::Tray),
                "{icons} icons: the plate"
            );
            assert_eq!(collapsed.tray, open.tray, "{icons} icons: the glyph");
            // Whatever is on the pointer's side of the chevron is where it was.
            for item in [Item::Volume, Item::Network, Item::Battery, Item::Bell] {
                assert_eq!(
                    collapsed.area(item),
                    open.area(item),
                    "{icons} icons: {item:?}"
                );
            }
            // The icons are all to the chevron's left.
            let chevron = open.area(Item::Tray).unwrap();
            assert!(open.tray_icons.iter().all(|r| r.right <= chevron.left));
        }
        // Too narrow for every icon: the chevron still does not move.
        for w in 300..=1400 {
            let collapsed = frame(&Inputs {
                tray: row(8, false),
                window_w: w,
                ..all_on()
            });
            let open = frame(&Inputs {
                tray: row(8, true),
                window_w: w,
                ..all_on()
            });
            assert_eq!(collapsed.area(Item::Tray), open.area(Item::Tray), "w {w}");
        }
    }

    #[test]
    fn the_icons_scale_with_the_monitor() {
        let one = frame(&Inputs {
            tray: row(2, true),
            ..inputs()
        });
        let two = frame(&Inputs {
            tray: row(2, true),
            dpi: 192,
            strip_h: scale(37, 192),
            window_w: 3840,
            ..inputs()
        });
        assert_eq!(two.tray_icons[0].width(), 2 * one.tray_icons[0].width());
        assert_eq!(
            two.area(Item::TrayIcon(1)).unwrap().width(),
            2 * one.area(Item::TrayIcon(1)).unwrap().width()
        );
    }

    #[test]
    fn a_row_that_does_not_fit_shows_the_first_icons_then_the_more_item_and_never_reaches_the_clock(
    ) {
        let i = Inputs {
            tray: row(8, true),
            ..all_on()
        };
        let (mut saw_more, mut saw_all, mut saw_partial) = (false, false, false);
        for w in 300..=1400 {
            let f = frame(&Inputs {
                window_w: w,
                ..i.clone()
            });
            let icons = f.tray_icons.len();
            saw_all |= icons == 8 && f.tray_more.is_none();
            saw_more |= f.tray_more.is_some();
            saw_partial |= f.tray_more.is_some() && icons > 0;
            // The icons are the first ones, in order, each with its plate.
            for n in 0..icons {
                assert!(
                    f.area(Item::TrayIcon(n as u16)).is_some(),
                    "w {w}: icon {n}"
                );
            }
            assert!(
                f.area(Item::TrayIcon(icons as u16)).is_none(),
                "w {w}: only the shown ones have a plate"
            );
            if let Some(more) = f.area(Item::TrayMore) {
                // The more item follows the icons and touches the chevron, which is next to the speaker.
                let chevron = f.area(Item::Tray).unwrap();
                assert_eq!(more.right, chevron.left, "w {w}");
                if icons > 0 {
                    assert_eq!(
                        f.area(Item::TrayIcon(icons as u16 - 1)).unwrap().right,
                        more.left,
                        "w {w}"
                    );
                }
                assert_eq!(more.width(), 30, "w {w}");
            }
            if let (Some(c), Some(_)) = (f.area(Item::Clock), f.area(Item::Tray)) {
                let row_left = f
                    .areas
                    .iter()
                    .filter(|a| matches!(a.item, Item::Tray | Item::TrayIcon(_) | Item::TrayMore))
                    .map(|a| a.rect.left)
                    .min()
                    .unwrap();
                assert!(
                    row_left >= c.right + GROUP_GAP,
                    "w {w}: the row reaches the clock"
                );
            }
            // The row and the items after it never overlap.
            for pair in f.areas.windows(2) {
                assert!(pair[0].rect.right <= pair[1].rect.left, "w {w}: {pair:?}");
            }
        }
        assert!(saw_all && saw_more && saw_partial);
    }

    #[test]
    fn the_title_is_cut_first_when_there_is_no_clock_and_the_row_takes_the_room() {
        // With a clock the row lives between the clock and the speaker, so the left text keeps its room; without one (a narrow
        // bar) the row takes room from the left text, which is cut before anything of the row.
        let narrow = |tray| Inputs {
            window_w: 800,
            clock: String::new(),
            title: Some("x".repeat(100)),
            tray,
            ..all_on()
        };
        let without = frame(&narrow(None));
        let with = frame(&narrow(row(4, true)));
        let width = |f: &Frame| {
            f.title
                .as_ref()
                .and_then(|t| t.style.max_width)
                .unwrap_or(u32::MAX)
        };
        assert!(
            width(&with) < width(&without),
            "the title gives up what the icons took: {} / {}",
            width(&with),
            width(&without)
        );
        assert_eq!(with.tray_icons.len(), 4, "every icon is still there");
    }

    #[test]
    fn a_click_finds_an_icon_and_the_chevron_and_the_gaps_find_nothing() {
        let f = frame(&Inputs {
            tray: row(2, true),
            ..all_on()
        });
        for item in [Item::Tray, Item::TrayIcon(0), Item::TrayIcon(1)] {
            let a = f.area(item).unwrap();
            assert_eq!(f.item_at((a.left + a.right) / 2, 20), Some(item));
        }
        let chevron = f.area(Item::Tray).unwrap();
        assert_eq!(
            f.item_at(chevron.left - 1, 20),
            Some(Item::TrayIcon(1)),
            "the last icon's plate ends where the chevron's begins"
        );
        assert_eq!(f.item_at(chevron.left, 1), None, "above the plates");
    }

    #[test]
    fn the_tray_chevron_is_the_first_item_a_narrow_bar_gives_up() {
        let i = Inputs {
            tray: row(3, false),
            title: Some("x".repeat(100)),
            ..all_on()
        };
        let (mut saw_all, mut saw_partial) = (false, false);
        for w in 100..=1400 {
            let f = frame(&Inputs {
                window_w: w,
                ..i.clone()
            });
            let group = [
                Item::Tray,
                Item::Volume,
                Item::Network,
                Item::Battery,
                Item::Bell,
            ];
            let shown: Vec<bool> = group.iter().map(|g| f.area(*g).is_some()).collect();
            for k in 0..group.len() - 1 {
                assert!(!shown[k] || shown[k + 1], "w {w}: {shown:?}");
            }
            saw_all |= shown.iter().all(|s| *s);
            saw_partial |= shown[0] != shown[4];
            if let Some(c) = f.area(Item::Clock) {
                assert!(
                    (c.left + c.right - w).abs() <= 1,
                    "w {w}: the clock stays centred"
                );
                if let Some(t) = f.area(Item::Tray) {
                    assert!(
                        t.left >= c.right + GROUP_GAP,
                        "w {w}: the chevron reaches the clock"
                    );
                }
            }
        }
        assert!(saw_all && saw_partial);
    }

    #[test]
    fn the_network_item_alone_takes_the_far_edge() {
        let f = frame(&Inputs {
            network: Some(Glyph::NetworkOff),
            bell: false,
            clock: String::new(),
            ..inputs()
        });
        assert!(f.clock.is_none());
        assert_eq!(f.area(Item::Network).unwrap().right, 1920 - 8);
    }

    #[test]
    fn the_volume_item_alone_takes_the_far_edge() {
        let f = frame(&Inputs {
            volume: Some(Glyph::Speaker0),
            bell: false,
            clock: String::new(),
            ..inputs()
        });
        assert!(f.clock.is_none());
        assert_eq!(f.area(Item::Volume).unwrap().right, 1920 - 8);
    }

    #[test]
    fn without_the_bell_the_clock_stays_in_the_middle_and_the_status_items_take_the_far_edge() {
        let f = frame(&Inputs {
            bell: false,
            ..all_on()
        });
        assert!(f.bell.is_none() && f.area(Item::Bell).is_none());
        assert_eq!(f.area(Item::Clock), frame(&inputs()).area(Item::Clock));
        assert_eq!(f.area(Item::Battery).unwrap().right, 1920 - 8);
    }

    #[test]
    fn a_long_title_is_cut_before_the_clock() {
        let long = "x".repeat(1000);
        for (window_w, dpi) in [
            (1920, 96),
            (1366, 96),
            (2560, 144),
            (1280, 120),
            (3840, 192),
        ] {
            let f = frame(&Inputs {
                window_w,
                dpi,
                title: Some(long.clone()),
                strip_h: scale(37, dpi),
                ..inputs()
            });
            let clock = f.area(Item::Clock).unwrap();
            let title = f.title.expect("a title with room is shown");
            assert!(
                title.style.max_width.is_some(),
                "the title is cut by an ellipsis"
            );
            assert_eq!(
                title.text, long,
                "the text is untouched; the rasteriser cuts it"
            );
            // The label reaches the group gap before the clock's plate and no further.
            let ink_end = ink_end(&title);
            assert!(
                ink_end + scale(PAD_X, dpi) + scale(GROUP_GAP, dpi) <= clock.left,
                "{window_w}@{dpi}: {ink_end} vs {clock:?}"
            );
        }
    }

    #[test]
    fn a_title_that_would_be_a_stub_is_dropped_and_the_name_stays() {
        let i = Inputs {
            window_w: 600,
            title: Some("x".repeat(100)),
            ..all_on()
        };
        let mut saw_cut = false;
        let mut saw_dropped = false;
        for w in (200..=1200).step_by(2) {
            let f = frame(&Inputs {
                window_w: w,
                ..i.clone()
            });
            if let (Some(_), Some(t)) = (&f.name, &f.title) {
                saw_cut |= t.style.max_width.is_some();
            }
            saw_dropped |= f.name.is_some() && f.title.is_none();
            if let (Some(n), Some(c)) = (f.area(Item::AppName), f.area(Item::Clock)) {
                assert!(
                    n.right + GROUP_GAP <= c.left,
                    "w {w}: the name reaches the clock"
                );
            }
        }
        assert!(saw_cut && saw_dropped);
    }

    #[test]
    fn on_a_narrow_bar_the_right_group_gives_up_items_but_never_touches_the_clock() {
        let i = Inputs {
            title: Some("x".repeat(100)),
            ..all_on()
        };
        let (mut saw_all, mut saw_partial, mut saw_no_clock) = (false, false, false);
        for w in 100..=1400 {
            let f = frame(&Inputs {
                window_w: w,
                ..i.clone()
            });
            let group = [Item::Volume, Item::Network, Item::Battery, Item::Bell];
            let shown: Vec<bool> = group.iter().map(|g| f.area(*g).is_some()).collect();
            // Items drop from the clock outwards: what is shown is a run that ends at the bell.
            for k in 0..3 {
                assert!(!shown[k] || shown[k + 1], "w {w}: {shown:?}");
            }
            saw_all |= shown.iter().all(|s| *s);
            saw_partial |= shown.iter().any(|s| *s) && !shown.iter().all(|s| *s);
            for w2 in f.areas.windows(2) {
                assert!(
                    w2[0].rect.right <= w2[1].rect.left,
                    "w {w}: plates overlap: {w2:?}"
                );
            }
            match f.area(Item::Clock) {
                Some(c) => {
                    assert!(
                        (c.left + c.right - w).abs() <= 1,
                        "w {w}: the clock is centred"
                    );
                    for a in f.areas.iter().filter(|a| a.item != Item::Clock) {
                        let apart = if a.rect.right <= c.left {
                            c.left - a.rect.right
                        } else {
                            a.rect.left - c.right
                        };
                        assert!(
                            apart >= GROUP_GAP,
                            "w {w}: {:?} is {apart} px from the clock",
                            a.item
                        );
                    }
                    for l in [&f.name, &f.title].into_iter().flatten() {
                        assert!(
                            ink_end(l) + PAD_X + GROUP_GAP <= c.left,
                            "w {w}: the left text reaches the clock"
                        );
                    }
                }
                None => saw_no_clock = true,
            }
        }
        assert!(saw_all && saw_partial && saw_no_clock);
    }

    #[test]
    fn a_long_name_is_cut_and_takes_no_title() {
        let f = frame(&Inputs {
            window_w: 560,
            name: Some("N".repeat(60)),
            ..inputs()
        });
        assert!(f.title.is_none());
        let n = f.name.as_ref().expect("the cut name is shown");
        assert!(n.style.max_width.is_some());
        assert!(
            f.area(Item::AppName).unwrap().right + GROUP_GAP <= f.area(Item::Clock).unwrap().left
        );
    }

    #[test]
    fn a_very_narrow_bar_keeps_the_logo() {
        let f = frame(&Inputs {
            window_w: 120,
            ..inputs()
        });
        assert!(f.area(Item::Logo).is_some() && f.name.is_none() && f.title.is_none());
        // The clock would touch the logo: it is left out, the bell stays.
        assert!(f.clock.is_none() && f.area(Item::Clock).is_none() && f.area(Item::Bell).is_some());
    }

    #[test]
    fn no_front_app_shows_the_logo_alone_on_the_left() {
        let f = frame(&Inputs {
            name: None,
            title: Some("ignored".into()),
            ..inputs()
        });
        assert!(f.name.is_none() && f.title.is_none());
        assert_eq!(
            f.areas.iter().map(|a| a.item).collect::<Vec<_>>(),
            [Item::Logo, Item::Clock, Item::Bell]
        );
    }

    #[test]
    fn no_title_leaves_the_name_alone() {
        let f = frame(&Inputs {
            title: None,
            ..inputs()
        });
        assert!(f.title.is_none() && f.name.is_some());
    }

    #[test]
    fn the_areas_are_in_the_strip_in_order_and_apart() {
        let f = frame(&inputs());
        let items: Vec<_> = f.areas.iter().map(|a| a.item).collect();
        assert_eq!(items, [Item::Logo, Item::AppName, Item::Clock, Item::Bell]);
        for a in &f.areas {
            assert!(
                a.rect.top > 0 && a.rect.bottom < 37 && a.rect.left >= 0 && a.rect.right <= 1920,
                "{a:?}"
            );
        }
        for w in f.areas.windows(2) {
            assert!(w[0].rect.right <= w[1].rect.left, "plates overlap: {w:?}");
        }
    }

    #[test]
    fn a_point_finds_its_item_and_the_gap_finds_none() {
        let f = frame(&inputs());
        let centre = |item: Item| {
            let r = f.area(item).unwrap();
            ((r.left + r.right) / 2, (r.top + r.bottom) / 2)
        };
        let with_tray = frame(&Inputs {
            tray: row(1, false),
            ..inputs()
        });
        let t = with_tray.area(Item::Tray).unwrap();
        assert_eq!(
            with_tray.item_at((t.left + t.right) / 2, 20),
            Some(Item::Tray)
        );
        for item in [Item::Logo, Item::AppName, Item::Clock, Item::Bell] {
            let (x, y) = centre(item);
            assert_eq!(f.item_at(x, y), Some(item));
        }
        let name = f.area(Item::AppName).unwrap();
        // The title is not clickable.
        assert_eq!(f.item_at(name.right + 30, 20), None);
        assert_eq!(f.item_at(name.left, 0), None, "above the plate");
        assert_eq!(f.item_at(-1, 20), None);
    }

    #[test]
    fn the_layout_scales_with_the_monitor() {
        let one = frame(&inputs());
        let two = frame(&Inputs {
            dpi: 192,
            strip_h: scale(37, 192),
            window_w: 3840,
            ..inputs()
        });
        // Fake text does not scale: the logo and bell plates double.
        assert_eq!(
            two.area(Item::Logo).unwrap().width(),
            2 * one.area(Item::Logo).unwrap().width()
        );
        assert_eq!(two.bell.unwrap().width(), 32);
        assert_eq!(two.logo.width(), 36);
    }

    #[test]
    fn the_texts_are_tidied_and_a_repeated_title_is_left_out() {
        assert_eq!(
            left_text(Some(" Finder "), Some("Docs\r\n- Work\t"), true),
            (Some("Finder".into()), Some("Docs - Work".into()))
        );
        assert_eq!(
            left_text(Some("Notepad"), Some("notepad"), true),
            (Some("Notepad".into()), None)
        );
        assert_eq!(
            left_text(Some("Finder"), Some("Docs"), false),
            (Some("Finder".into()), None)
        );
        assert_eq!(
            left_text(Some("Finder"), Some("  "), true),
            (Some("Finder".into()), None)
        );
        assert_eq!(
            left_text(Some(" "), Some("Docs"), true),
            (None, None),
            "no name, no title"
        );
        assert_eq!(left_text(None, Some("Docs"), true), (None, None));
    }

    #[test]
    fn the_text_never_scales_below_the_floor_and_keeps_its_weights() {
        // top_bar.scale 0.25 .. 0.75 on a 100 % monitor.
        for dpi in [24, 48, 72] {
            let st = styles(dpi);
            assert_eq!([st.name.px, st.text.px], [12, 12], "dpi {dpi}");
        }
        let full = styles(96);
        assert_eq!([full.name.px, full.text.px], [13, 13]);
        let big = styles(192);
        assert_eq!([big.name.px, big.text.px], [26, 26]);
        let st = styles(96);
        assert_eq!(
            [st.name.weight, st.text.weight],
            [Weight::Semibold, Weight::Regular]
        );
    }

    #[test]
    fn the_strip_grows_to_hold_text_that_cannot_shrink() {
        // Fake images are 21 tall: 17 of ink. At 100 %: 17 + 2 * 3 = 23, under the 37 of the setting.
        assert_eq!(min_strip_h(96, &Fake), 23);
        // At 50 % the setting gives 19 but the text still needs 17 + 2 * 2.
        assert_eq!(min_strip_h(48, &Fake), 17 + 4);
        assert!(min_strip_h(48, &Fake) > scale(37, 48) - 1);
        // Nothing measurable: only the insets.
        struct Nothing;
        impl Measure for Nothing {
            fn image(&self, _: &str, _: TextStyle) -> Option<[i32; 2]> {
                None
            }
        }
        assert_eq!(min_strip_h(96, &Nothing), 6);
    }

    #[test]
    fn the_background_strip_is_the_whole_window_edge_to_edge_and_square() {
        let p = background(true, 1920, 37).expect("a piece while the background is on");
        assert_eq!(
            p.rect,
            Rect {
                left: 0,
                top: 0,
                right: 1920,
                bottom: 37
            }
        );
        assert_eq!(p.radius, 0);
        assert!(
            background(false, 1920, 37).is_none(),
            "no piece while it is off: no glass, no source"
        );
        for (w, h) in [(2560, 28), (1920, 37), (3840, 56)] {
            let p = background(true, w, h).unwrap();
            assert_eq!(
                (
                    p.rect.left,
                    p.rect.top,
                    p.rect.width(),
                    p.rect.height(),
                    p.radius
                ),
                (0, 0, w, h, 0)
            );
        }
    }

    #[test]
    fn the_strip_has_one_hairline_along_its_bottom_edge_only() {
        assert_eq!(
            strip_line(1920, 37),
            Rect {
                left: 0,
                top: 36,
                right: 1920,
                bottom: 37
            }
        );
        // One physical pixel at every scale: a 200 % bar (56 px) has the same hairline.
        assert_eq!(
            strip_line(2560, 56),
            Rect {
                left: 0,
                top: 55,
                right: 2560,
                bottom: 56
            }
        );
        for strip_h in [1, 24, 37, 111] {
            let l = strip_line(1920, strip_h);
            assert!(
                l.bottom == strip_h && l.left == 0 && l.right == 1920 && l.height() == 1,
                "strip {strip_h}: {l:?}"
            );
        }
        assert_eq!(strip_line(1920, 0).height(), 0, "no bar, no line");
    }

    fn only(item: &str) -> ItemBackground {
        let mut b = ItemBackground::default();
        match item {
            "windows" => b.windows = true,
            "app" => b.app = true,
            "clock" => b.clock = true,
            "tray" => b.tray = true,
            "volume" => b.volume = true,
            "network" => b.network = true,
            "battery" => b.battery = true,
            "bell" => b.bell = true,
            other => panic!("{other}"),
        }
        b
    }

    fn every_element() -> Inputs {
        Inputs {
            tray: row(3, true),
            ..all_on()
        }
    }

    #[test]
    fn each_element_toggle_gives_a_plate_behind_that_element_only() {
        let f = frame(&every_element());
        assert!(
            plates(&f, &ItemBackground::default(), 37, 96).is_empty(),
            "all off: no plates, no glass"
        );
        for (name, item) in [
            ("windows", Item::Logo),
            ("app", Item::AppName),
            ("clock", Item::Clock),
            ("tray", Item::Tray),
            ("volume", Item::Volume),
            ("network", Item::Network),
            ("battery", Item::Battery),
            ("bell", Item::Bell),
        ] {
            let b = only(name);
            assert!(has_plate(&b, item), "{name}");
            let p = plates(&f, &b, 37, 96);
            assert_eq!(p.len(), 1, "{name}");
            assert_eq!(p[0].0, item, "{name}");
            // The hover plate's rectangle (2 px in from the strip's top and bottom), drawn in by 3 px on each side, as a pill.
            let area = f.area(item).unwrap();
            let want = if item == Item::AppName {
                f.app_island.unwrap()
            } else {
                area
            };
            assert_eq!(
                p[0].1.rect,
                Rect {
                    left: want.left + 3,
                    right: want.right - 3,
                    ..want
                },
                "{name}"
            );
            assert_eq!(p[0].1.radius, want.height() / 2, "{name}");
            assert_eq!((p[0].1.rect.top, p[0].1.rect.bottom), (2, 35), "{name}");
        }
        let all = ItemBackground {
            windows: true,
            app: true,
            clock: true,
            tray: true,
            volume: true,
            network: true,
            battery: true,
            bell: true,
        };
        assert_eq!(plates(&f, &all, 37, 96).len(), 8);
    }

    #[test]
    fn the_app_plate_wraps_the_name_and_the_title_and_the_click_area_stays_the_names() {
        let f = frame(&inputs());
        let name = f.area(Item::AppName).unwrap();
        let island = f.app_island.unwrap();
        let title = f.title.as_ref().unwrap();
        // "Documents": 9 chars * 7 px of ink, one padding (7) after it.
        assert_eq!(
            island,
            Rect {
                right: title.origin[0] as i32 + TEXT_PAD + 9 * 7 + 7,
                ..name
            }
        );
        assert!(island.right > name.right);
        // A cut title ends the island at the cut ink, not at the full text.
        let long = frame(&Inputs {
            title: Some("A very long window title that cannot fit before the clock at all".into()),
            window_w: 700,
            ..inputs()
        });
        let (cut, island) = (long.title.as_ref().unwrap(), long.app_island.unwrap());
        assert!(
            island.right <= long.area(Item::Clock).unwrap().left,
            "the island stays left of the clock: {island:?}"
        );
        assert_eq!(island.right, ink_end(cut) + 7);
        // Without a title the island is the name's own plate; without a name there is none.
        let bare = frame(&Inputs {
            title: None,
            ..inputs()
        });
        assert_eq!(bare.app_island, bare.area(Item::AppName));
        let none = frame(&Inputs {
            name: None,
            title: None,
            ..inputs()
        });
        assert!(none.app_island.is_none() && plates(&none, &only("app"), 37, 96).is_empty());
    }

    #[test]
    fn a_plate_exists_only_for_an_element_that_is_on_the_bar() {
        let all = ItemBackground {
            windows: true,
            app: true,
            clock: true,
            tray: true,
            volume: true,
            network: true,
            battery: true,
            bell: true,
        };
        // Items that are switched off or absent have an area to switch on and no plate.
        let sparse = frame(&Inputs {
            bell: false,
            ..inputs()
        });
        let items: Vec<Item> = plates(&sparse, &all, 37, 96)
            .into_iter()
            .map(|(i, _)| i)
            .collect();
        assert_eq!(items, [Item::Logo, Item::AppName, Item::Clock]);
        // A narrow bar drops the right group from the clock inwards: no plate for what was dropped.
        let narrow = frame(&Inputs {
            window_w: 440,
            ..every_element()
        });
        let on_bar: Vec<Item> = narrow
            .areas
            .iter()
            .map(|a| a.item)
            .filter(|i| !matches!(i, Item::TrayIcon(_) | Item::TrayMore))
            .collect();
        let plated: Vec<Item> = plates(&narrow, &all, 37, 96)
            .into_iter()
            .map(|(i, _)| i)
            .collect();
        assert_eq!(plated, on_bar);
        assert!(
            !plated.contains(&Item::Tray)
                && !plated.contains(&Item::Volume)
                && plated.contains(&Item::Network),
            "{plated:?}"
        );
        // Plates stay inside the window.
        for (_, p) in plates(&narrow, &all, 37, 96) {
            assert!(p.rect.left >= 0 && p.rect.right <= 440 && p.rect.width() > 0);
        }
        // No clock (the logo would crowd it): no clock plate either.
        let tiny = frame(&Inputs {
            window_w: 150,
            ..every_element()
        });
        assert!(tiny.area(Item::Clock).is_none());
        assert!(!plates(&tiny, &all, 37, 96)
            .iter()
            .any(|(i, _)| *i == Item::Clock));
    }

    #[test]
    fn the_tray_plate_is_behind_the_chevron_only_not_the_inline_icons() {
        let all = ItemBackground {
            windows: true,
            app: true,
            clock: true,
            tray: true,
            volume: true,
            network: true,
            battery: true,
            bell: true,
        };
        let f = frame(&Inputs {
            tray: row(20, true),
            window_w: 700,
            ..all_on()
        });
        assert!(
            f.tray_more.is_some() && !f.tray_icons.is_empty(),
            "icons and the more item are on the bar"
        );
        let items: Vec<Item> = plates(&f, &all, 37, 96)
            .into_iter()
            .map(|(i, _)| i)
            .collect();
        assert!(items.contains(&Item::Tray));
        assert!(
            items
                .iter()
                .all(|i| !matches!(i, Item::TrayIcon(_) | Item::TrayMore)),
            "{items:?}"
        );
    }

    #[test]
    fn plates_keep_the_room_the_overlay_needs_at_every_scale() {
        let all = ItemBackground {
            windows: true,
            app: true,
            clock: true,
            tray: true,
            volume: true,
            network: true,
            battery: true,
            bell: true,
        };
        for dpi in [24, 48, 72, 96, 144, 192, 288] {
            let strip_h = scale(37, dpi).max(24);
            let f = compose(
                &Inputs {
                    dpi,
                    strip_h,
                    window_w: 2560,
                    ..every_element()
                },
                &Fake,
            );
            for (item, p) in plates(&f, &all, strip_h, dpi) {
                assert!(
                    p.rect.top >= 2 && strip_h - p.rect.bottom >= 2,
                    "dpi {dpi} {item:?}: {p:?}"
                );
                assert!(
                    p.rect.height() > 0 && p.radius == p.rect.height() / 2,
                    "dpi {dpi} {item:?}: {p:?}"
                );
            }
        }
    }

    #[test]
    fn plates_never_touch_each_other_and_the_hover_rectangles_stay_as_they_are() {
        let all = ItemBackground {
            windows: true,
            app: true,
            clock: true,
            tray: true,
            volume: true,
            network: true,
            battery: true,
            bell: true,
        };
        for dpi in [72, 96, 120, 144, 192, 288] {
            let strip_h = scale(37, dpi);
            for window_w in [900, 1920, 2560] {
                let f = compose(
                    &Inputs {
                        dpi,
                        strip_h,
                        window_w,
                        ..every_element()
                    },
                    &Fake,
                );
                let before = f.areas.clone();
                let p = plates(&f, &all, strip_h, dpi);
                assert!(p.len() >= 5, "{dpi}@{window_w}: {} plates", p.len());
                // The plates are in the order of the bar: a gap of two insets (at least 2 px) between neighbours.
                for w in p.windows(2) {
                    let gap = w[1].1.rect.left - w[0].1.rect.right;
                    assert!(
                        gap >= 2,
                        "{dpi}@{window_w}: {:?} and {:?} are {gap} px apart",
                        w[0],
                        w[1]
                    );
                }
                for (item, piece) in &p {
                    let hover = f.area(*item).unwrap();
                    let hover = if *item == Item::AppName {
                        f.app_island.unwrap()
                    } else {
                        hover
                    };
                    assert!(
                        piece.rect.left > hover.left && piece.rect.right < hover.right,
                        "{dpi} {item:?}: inside its hover rectangle"
                    );
                    assert!(
                        piece.rect.width() > hover.width() / 2,
                        "{dpi} {item:?}: still a pill and not a dot"
                    );
                }
                assert_eq!(f.areas, before, "the hover rectangles do not move");
            }
        }
        // Abutting hover plates (the right group) and the logo with the app: 6 px apart at 100 %.
        let f = frame(&every_element());
        let p = plates(&f, &all, 37, 96);
        assert_eq!(
            f.area(Item::Volume).unwrap().right,
            f.area(Item::Network).unwrap().left,
            "the hover plates touch"
        );
        let (volume, network) = (
            p.iter().find(|(i, _)| *i == Item::Volume).unwrap().1.rect,
            p.iter().find(|(i, _)| *i == Item::Network).unwrap().1.rect,
        );
        assert_eq!(network.left - volume.right, 6);
    }

    #[test]
    fn the_reserve_is_as_tall_as_a_plate_and_never_below_the_overlay_room() {
        let all = ItemBackground {
            windows: true,
            app: true,
            clock: true,
            tray: true,
            volume: true,
            network: true,
            battery: true,
            bell: true,
        };
        for dpi in [24, 48, 72, 96, 144, 192, 288] {
            let strip_h = scale(37, dpi).max(24);
            let r = plate_reserve(strip_h, dpi);
            let f = compose(
                &Inputs {
                    dpi,
                    strip_h,
                    window_w: 2560,
                    ..every_element()
                },
                &Fake,
            );
            for (item, p) in plates(&f, &all, strip_h, dpi) {
                assert_eq!(
                    p.rect.height(),
                    r.rect.height(),
                    "dpi {dpi} {item:?}: every plate has the reserve's height"
                );
            }
            assert!(
                r.rect.top >= PLATE_GLASS_ROOM
                    && strip_h - r.rect.bottom >= PLATE_GLASS_ROOM
                    && r.rect.width() >= r.rect.height(),
                "dpi {dpi}: {r:?}"
            );
            assert_eq!(r.radius, r.rect.height() / 2);
        }
        assert_eq!(
            plate_reserve(37, 96).rect,
            Rect {
                left: 0,
                top: 2,
                right: 4 * 33,
                bottom: 35
            }
        );
    }

    /// A face whose `1` is 3 px narrower than the other digits (7 px), the colon 4 px, other characters 7 px.
    struct Proportional;

    impl Measure for Proportional {
        fn image(&self, text: &str, _: TextStyle) -> Option<[i32; 2]> {
            let ink: i32 = text
                .chars()
                .map(|c| match c {
                    '1' => 4,
                    ':' => 4,
                    _ => 7,
                })
                .sum();
            (!text.is_empty()).then_some([ink + 2 * TEXT_PAD, 21])
        }
    }

    #[test]
    fn the_clock_plate_does_not_move_or_resize_as_the_time_changes() {
        let at = |clock: &str| {
            compose(
                &Inputs {
                    clock: clock.into(),
                    ..inputs()
                },
                &Proportional,
            )
        };
        let (narrow, wide) = (at("11:11"), at("20:08"));
        let (a, b) = (
            narrow.area(Item::Clock).unwrap(),
            wide.area(Item::Clock).unwrap(),
        );
        assert_eq!(
            a, b,
            "the same click area for the narrowest and the widest time"
        );
        // Reserved: 4 digits of 7 px and a colon of 4 px, plus the padding on both sides; centred on the bar.
        assert_eq!(a.width(), 4 * 7 + 4 + 14);
        assert_eq!(a.left, (1920 - a.width()) / 2);
        // The text starts at the plate's left padding whatever it says.
        let (x_narrow, x_wide) = (
            narrow.clock.unwrap().origin[0],
            wide.clock.unwrap().origin[0],
        );
        assert_eq!(x_narrow, x_wide);
        assert_eq!(x_wide, (a.left + 7 - 2) as f32);
    }

    #[test]
    fn zero_percent_opacity_has_no_background_piece() {
        for (on, pct, shown) in [
            (false, 70, false),
            (false, 0, false),
            (true, 0, false),
            (true, 1, true),
            (true, 100, true),
        ] {
            assert_eq!(background_shown(on, pct), shown, "on {on}, {pct} %");
            let piece = background(background_shown(on, pct), 1920, 37);
            assert_eq!(piece.is_some(), shown, "on {on}, {pct} %");
        }
    }

    #[test]
    fn a_failed_measure_leaves_the_text_out_not_the_logo() {
        struct Nothing;
        impl Measure for Nothing {
            fn image(&self, _: &str, _: TextStyle) -> Option<[i32; 2]> {
                None
            }
        }
        let f = compose(&inputs(), &Nothing);
        assert!(f.name.is_none() && f.clock.is_none());
        assert!(f.bell.is_some() && f.area(Item::Logo).is_some());
    }
}

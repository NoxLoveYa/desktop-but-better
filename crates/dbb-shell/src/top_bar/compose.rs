//! The content of the top bar as pure layout (docs/shell-design.md 6.4 and 12a, `visual-design.md` §2).
//!
//! The bar is the macOS menu bar: no glass, no island backgrounds, only glyphs and text over the wallpaper, and a
//! rounded translucent plate behind the item the pointer is on.
//!
//! ```text
//! [Windows] Finder  Documents - Projects…        [speaker] [network] [battery 83%]  Fri 4 Dec 21:42  [bell]
//!   logo    name    title (70 %, ellipsis)         volume    network    battery          clock            notification icon
//! ```
//!
//! The status items (M3: volume, network and battery now; the chevron later) sit left of the clock, in the order of
//! `visual-design.md` 4 (chevron, volume, network, battery).
//!
//! [`compose`] turns the texts and the strip size into a [`Frame`]: the glyph boxes, one label per text and the click
//! areas (which are also the plates), all in window pixels. Text widths come from a [`Measure`] (GDI in the shell, a
//! fake in the tests), so the title is cut by an ellipsis before it reaches the clock.

use dbb_win::{glyph::Glyph, text::TextStyle};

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
/// The smallest gap between the left group and the clock.
const GROUP_GAP: i32 = 12;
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
    /// Click and hover areas, left to right.
    pub areas: Vec<Area>,
}

impl Frame {
    /// The item under a point of the window, if any.
    pub fn item_at(&self, x: i32, y: i32) -> Option<Item> {
        self.areas.iter().find(|a| x >= a.rect.left && x < a.rect.right && y >= a.rect.top && y < a.rect.bottom).map(|a| a.item)
    }

    /// The plate of an item.
    pub fn area(&self, item: Item) -> Option<Rect> {
        self.areas.iter().find(|a| a.item == item).map(|a| a.rect)
    }
}

/// The name and the title the left group shows for a front app: both trimmed, control characters and runs of blanks
/// turned into one space; the title is left out when the setting is off, when it is empty or when it only repeats the
/// name (a window titled "Notepad" of the app "Notepad").
pub fn left_text(name: Option<&str>, title: Option<&str>, show_title: bool) -> (Option<String>, Option<String>) {
    fn tidy(s: &str) -> Option<String> {
        let words: Vec<&str> = s.split(|c: char| c.is_whitespace() || c.is_control()).filter(|w| !w.is_empty()).collect();
        (!words.is_empty()).then(|| words.join(" "))
    }
    let Some(name) = name.and_then(tidy) else { return (None, None) };
    let title = title.filter(|_| show_title).and_then(tidy).filter(|t| !t.eq_ignore_ascii_case(&name));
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
    Some(Placed { ink_w: (img[0] - 2 * TEXT_PAD).max(0), img })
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
    Styles { name: TextStyle::semibold(px), text: TextStyle::regular(px) }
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

/// Lays out the strip: the left group (logo, name, title) and the right group (clock, bell).
pub fn compose(i: &Inputs, measure: &dyn Measure) -> Frame {
    let s = |px: i32| scale(px, i.dpi);
    let Styles { name: name_style, text: text_style } = styles(i.dpi);
    let (edge, pad) = (s(EDGE), s(PAD_X));
    let (logo_px, bell_px, volume_px, network_px, battery_px) = (s(LOGO_PX), s(BELL_PX), s(VOLUME_PX), s(NETWORK_PX), s(BATTERY_PX));
    let plate_inset = s(PLATE_INSET_Y).min(i.strip_h / 4);
    let plate = |left: i32, right: i32| Rect { left, top: plate_inset, right, bottom: i.strip_h - plate_inset };
    let glyph_box = |at: i32, px: i32| {
        let top = (i.strip_h - px) / 2;
        Rect { left: at, top, right: at + px, bottom: top + px }
    };
    let label_at = |x: i32, p: &Placed, text: &str, style: TextStyle, opacity: f32| Label {
        text: text.to_string(),
        style,
        origin: [(x - TEXT_PAD) as f32, ((i.strip_h - p.img[1]) / 2) as f32],
        opacity,
    };
    let mut areas = Vec::new();

    // --- right group, from the edge: bell, then the clock to its left ---------------------------------------------
    let mut right = i.window_w - edge;
    let bell = i.bell.then(|| {
        let left = right - bell_px - 2 * pad;
        areas.push(Area { item: Item::Bell, rect: plate(left, right) });
        right = left;
        glyph_box(left + pad, bell_px)
    });
    let clock = place(measure, &i.clock, text_style);
    let clock_label = clock.as_ref().map(|c| {
        let left = right - c.ink_w - 2 * pad;
        areas.push(Area { item: Item::Clock, rect: plate(left, right) });
        right = left;
        label_at(left + pad, c, &i.clock, text_style, 1.0)
    });
    // The status items left of the clock, from the clock outwards: battery, network, then volume (`visual-design.md` 4).
    let mut battery_text = None;
    let battery = i.battery.as_ref().map(|b| {
        // The percentage is part of the item: its plate wraps the glyph and the text. Without a measurable text the
        // item is the glyph alone.
        let text = place(measure, &b.text, text_style);
        let text_w = text.as_ref().map_or(0, |p| p.ink_w + s(BATTERY_GAP));
        let left = right - battery_px - text_w - 2 * pad;
        areas.push(Area { item: Item::Battery, rect: plate(left, right) });
        right = left;
        if let Some(p) = &text {
            battery_text = Some(label_at(left + pad + battery_px + s(BATTERY_GAP), p, &b.text, text_style, 1.0));
        }
        (glyph_box(left + pad, battery_px), b.glyph)
    });
    let network = i.network.map(|glyph| {
        let left = right - network_px - 2 * pad;
        areas.push(Area { item: Item::Network, rect: plate(left, right) });
        right = left;
        (glyph_box(left + pad, network_px), glyph)
    });
    let volume = i.volume.map(|glyph| {
        let left = right - volume_px - 2 * pad;
        areas.push(Area { item: Item::Volume, rect: plate(left, right) });
        right = left;
        (glyph_box(left + pad, volume_px), glyph)
    });
    // `right` is now the left edge of the right group (the window's right edge minus the edge when it is empty).
    let limit = if bell.is_some() || clock_label.is_some() || volume.is_some() || network.is_some() || battery.is_some() {
        right - s(GROUP_GAP)
    } else {
        i.window_w - edge
    };

    // --- left group: logo, name, title ----------------------------------------------------------------------------
    let logo_plate = plate(edge, edge + logo_px + 2 * pad);
    let logo = glyph_box(edge + pad, logo_px);
    areas.push(Area { item: Item::Logo, rect: logo_plate });

    // Ink of the name starts one padding after the logo's plate; the text ends one padding before the limit.
    let name_x = logo_plate.right + pad;
    let room = (limit - pad - name_x).max(0) + 2 * pad;
    let (name_text, title_text) =
        fit_texts(measure, i.name.as_deref(), i.title.as_deref(), name_style, text_style, room, 2 * pad, s(MIN_NAME), s(MIN_TITLE));
    let mut x = name_x;
    let name = name_text.map(|(text, p, style)| {
        areas.push(Area { item: Item::AppName, rect: plate(x - pad, x + p.ink_w + pad) });
        let l = label_at(x, &p, &text, style, 1.0);
        x += p.ink_w + 2 * pad;
        l
    });
    let title = title_text.map(|(text, p, style)| label_at(x, &p, &text, style, super::style::TITLE_OPACITY));

    areas.sort_by_key(|a| a.rect.left);
    Frame { logo, name, title, clock: clock_label, bell, volume, network, battery, battery_text, areas }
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
    let Some(name) = name else { return (None, None) };
    let after_gap = room - gap;
    if after_gap <= 0 {
        return (None, None);
    }
    let Some(whole) = place(measure, name, name_style) else { return (None, None) };
    let fitted = |text: &str, p: Placed, style: TextStyle| Some((text.to_string(), p, style));

    if whole.ink_w > after_gap {
        // The name alone is too long: cut it and show no title.
        if after_gap < min_name {
            return (None, None);
        }
        let style = cut(name_style, after_gap);
        return (place(measure, name, style).and_then(|p| fitted(name, p, style)), None);
    }
    let name_whole = fitted(name, whole, name_style);

    let Some((title, p)) = title.and_then(|t| place(measure, t, title_style).map(|p| (t, p))) else {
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
        }
    }

    fn battery_item(text: &str) -> Option<battery::Item> {
        Some(battery::Item { glyph: Glyph::Battery4, text: text.into() })
    }

    fn frame(i: &Inputs) -> Frame {
        compose(i, &Fake)
    }

    #[test]
    fn the_left_group_runs_logo_name_title_from_the_edge() {
        let f = frame(&inputs());
        // Logo: plate 8..8+18+14 = 8..40, glyph 18 wide centred in it.
        assert_eq!(f.area(Item::Logo).unwrap(), Rect { left: 8, top: 2, right: 40, bottom: 35 });
        assert_eq!(f.logo, Rect { left: 15, top: 9, right: 33, bottom: 27 });
        // Name ink starts a padding after the plate; its own plate wraps it with the same padding.
        let (n, t) = (f.name.as_ref().unwrap(), f.title.as_ref().unwrap());
        assert_eq!(n.origin[0], 40.0 + 7.0 - 2.0);
        assert_eq!(f.area(Item::AppName).unwrap(), Rect { left: 40, top: 2, right: 40 + 14 + 42, bottom: 35 });
        // The title follows the name by two paddings of ink, and carries the title opacity.
        assert_eq!(t.origin[0], 40.0 + 7.0 + 42.0 + 14.0 - 2.0);
        assert_eq!(t.opacity, super::super::style::TITLE_OPACITY);
        assert!(t.style.max_width.is_none(), "a title that fits is not cut");
        // Text is centred vertically in the strip: (37 - 21) / 2.
        assert_eq!(n.origin[1], 8.0);
    }

    #[test]
    fn the_right_group_is_clock_then_bell_at_the_far_edge() {
        let f = frame(&inputs());
        let (bell_plate, clock_plate) = (f.area(Item::Bell).unwrap(), f.area(Item::Clock).unwrap());
        // Bell: 16 + 2 * 7 wide, its right edge 8 from the window's.
        assert_eq!(bell_plate, Rect { left: 1920 - 8 - 30, top: 2, right: 1920 - 8, bottom: 35 });
        let bell = f.bell.unwrap();
        assert_eq!((bell.width(), bell.height()), (16, 16));
        assert_eq!(bell.left, bell_plate.left + 7);
        // Clock: 15 chars * 7 + 14, directly left of the bell's plate.
        assert_eq!(clock_plate.right, bell_plate.left);
        assert_eq!(clock_plate.width(), 105 + 14);
        assert_eq!(f.clock.unwrap().origin[0], (clock_plate.left + 7 - 2) as f32);
    }

    #[test]
    fn the_volume_item_sits_left_of_the_clock() {
        let f = frame(&Inputs { volume: Some(Glyph::Speaker2), ..inputs() });
        let (clock, volume) = (f.area(Item::Clock).unwrap(), f.area(Item::Volume).unwrap());
        // 18 + 2 * 7 wide, directly left of the clock's plate; the bell and the clock keep their places.
        assert_eq!(volume, Rect { left: clock.left - 32, top: 2, right: clock.left, bottom: 35 });
        let (glyph_box, glyph) = f.volume.unwrap();
        assert_eq!(glyph, Glyph::Speaker2);
        assert_eq!((glyph_box.width(), glyph_box.height()), (18, 18));
        assert_eq!(glyph_box.left, volume.left + 7);
        let without = frame(&inputs());
        assert_eq!(f.area(Item::Clock), without.area(Item::Clock));
        assert_eq!(f.area(Item::Bell), without.area(Item::Bell));
        let items: Vec<_> = f.areas.iter().map(|a| a.item).collect();
        assert_eq!(items, [Item::Logo, Item::AppName, Item::Volume, Item::Clock, Item::Bell]);
        assert!(without.volume.is_none() && without.area(Item::Volume).is_none());
    }

    #[test]
    fn the_title_is_cut_before_the_volume_item() {
        let long = "x".repeat(1000);
        let f = frame(&Inputs { volume: Some(Glyph::Speaker3), title: Some(long), ..inputs() });
        let title = f.title.as_ref().expect("a title with room is shown");
        let width = Fake.image(&title.text, title.style).unwrap()[0];
        let ink_end = title.origin[0] as i32 + width - TEXT_PAD;
        assert!(ink_end + PAD_X + GROUP_GAP <= f.area(Item::Volume).unwrap().left, "{ink_end}");
    }

    #[test]
    fn the_network_item_sits_between_the_volume_item_and_the_clock() {
        let f = frame(&Inputs { volume: Some(Glyph::Speaker2), network: Some(Glyph::Wifi3), ..inputs() });
        let (clock, network, volume) = (f.area(Item::Clock).unwrap(), f.area(Item::Network).unwrap(), f.area(Item::Volume).unwrap());
        // 18 + 2 * 7 wide each, directly left of the clock's plate, the speaker left of the network item.
        assert_eq!(network, Rect { left: clock.left - 32, top: 2, right: clock.left, bottom: 35 });
        assert_eq!(volume, Rect { left: network.left - 32, top: 2, right: network.left, bottom: 35 });
        let (glyph_box, glyph) = f.network.unwrap();
        assert_eq!(glyph, Glyph::Wifi3);
        assert_eq!((glyph_box.width(), glyph_box.height()), (18, 18));
        assert_eq!(glyph_box.left, network.left + 7);
        let items: Vec<_> = f.areas.iter().map(|a| a.item).collect();
        assert_eq!(items, [Item::Logo, Item::AppName, Item::Volume, Item::Network, Item::Clock, Item::Bell]);
        // The network item alone moves nothing else.
        let alone = frame(&Inputs { network: Some(Glyph::Ethernet), ..inputs() });
        assert_eq!(alone.area(Item::Clock), f.area(Item::Clock));
        assert_eq!(alone.area(Item::Network), f.area(Item::Network));
        assert!(alone.volume.is_none() && frame(&inputs()).network.is_none());
        assert!(frame(&inputs()).area(Item::Network).is_none());
    }

    #[test]
    fn the_title_is_cut_before_the_leftmost_status_item() {
        let long = "x".repeat(1000);
        let f = frame(&Inputs { volume: Some(Glyph::Speaker3), network: Some(Glyph::Wifi1), title: Some(long), ..inputs() });
        let title = f.title.as_ref().expect("a title with room is shown");
        let width = Fake.image(&title.text, title.style).unwrap()[0];
        let ink_end = title.origin[0] as i32 + width - TEXT_PAD;
        assert!(ink_end + PAD_X + GROUP_GAP <= f.area(Item::Volume).unwrap().left, "{ink_end}");
        // Without the volume item the network item is the one it stays clear of.
        let f = frame(&Inputs { network: Some(Glyph::Wifi1), title: Some("x".repeat(1000)), ..inputs() });
        let title = f.title.as_ref().unwrap();
        let width = Fake.image(&title.text, title.style).unwrap()[0];
        assert!(title.origin[0] as i32 + width - TEXT_PAD + PAD_X + GROUP_GAP <= f.area(Item::Network).unwrap().left);
    }

    #[test]
    fn the_battery_item_sits_between_the_network_item_and_the_clock() {
        let f = frame(&Inputs { volume: Some(Glyph::Speaker2), network: Some(Glyph::Wifi3), battery: battery_item("83%"), ..inputs() });
        let (clock, battery, network, volume) = (f.area(Item::Clock).unwrap(), f.area(Item::Battery).unwrap(), f.area(Item::Network).unwrap(), f.area(Item::Volume).unwrap());
        // 20 (glyph) + 2 (gap) + 21 (three characters) + 2 * 7 wide, directly left of the clock's plate; then the network
        // item and the speaker (`visual-design.md` 4: volume, network, battery).
        assert_eq!(battery, Rect { left: clock.left - 57, top: 2, right: clock.left, bottom: 35 });
        assert_eq!(network.right, battery.left);
        assert_eq!(volume.right, network.left);
        let (glyph_box, glyph) = f.battery.unwrap();
        assert_eq!(glyph, Glyph::Battery4);
        assert_eq!((glyph_box.width(), glyph_box.height()), (20, 20));
        assert_eq!((glyph_box.left, glyph_box.top), (battery.left + 7, (37 - 20) / 2));
        // The percentage follows the glyph box by the gap; text is centred vertically like the clock's.
        let text = f.battery_text.as_ref().unwrap();
        assert_eq!(text.text, "83%");
        assert_eq!(text.origin, [(glyph_box.right + BATTERY_GAP - TEXT_PAD) as f32, 8.0]);
        assert_eq!(text.opacity, 1.0);
        // The ink of the text ends one padding before the plate's end.
        assert_eq!(text.origin[0] as i32 + TEXT_PAD + 21 + PAD_X, battery.right);
        let items: Vec<_> = f.areas.iter().map(|a| a.item).collect();
        assert_eq!(items, [Item::Logo, Item::AppName, Item::Volume, Item::Network, Item::Battery, Item::Clock, Item::Bell]);
        // The battery item moves neither the clock nor the bell.
        let without = frame(&Inputs { volume: Some(Glyph::Speaker2), network: Some(Glyph::Wifi3), ..inputs() });
        assert_eq!(f.area(Item::Clock), without.area(Item::Clock));
        assert_eq!(f.area(Item::Bell), without.area(Item::Bell));
        assert!(without.battery.is_none() && without.battery_text.is_none() && without.area(Item::Battery).is_none());
    }

    #[test]
    fn the_battery_item_alone_takes_the_far_edge_and_a_wider_text_widens_its_plate() {
        let f = frame(&Inputs { battery: battery_item("100%"), bell: false, clock: String::new(), ..inputs() });
        assert!(f.clock.is_none());
        let plate = f.area(Item::Battery).unwrap();
        assert_eq!(plate.right, 1920 - 8);
        assert_eq!(plate.width(), 20 + 2 + 28 + 14, "four characters");
        // 100 % is wider than 9 %: the item grows to the left only.
        let nine = frame(&Inputs { battery: battery_item("9%"), bell: false, clock: String::new(), ..inputs() });
        assert_eq!(nine.area(Item::Battery).unwrap().width(), 20 + 2 + 14 + 14);
        assert_eq!(nine.area(Item::Battery).unwrap().right, plate.right);
    }

    #[test]
    fn the_title_is_cut_before_the_battery_item_when_it_is_the_leftmost() {
        let long = "x".repeat(1000);
        let f = frame(&Inputs { battery: battery_item("83%"), title: Some(long), ..inputs() });
        let title = f.title.as_ref().expect("a title with room is shown");
        let width = Fake.image(&title.text, title.style).unwrap()[0];
        assert!(title.origin[0] as i32 + width - TEXT_PAD + PAD_X + GROUP_GAP <= f.area(Item::Battery).unwrap().left);
    }

    #[test]
    fn a_text_that_cannot_be_measured_leaves_the_glyph_alone_in_its_plate() {
        struct NoText;
        impl Measure for NoText {
            fn image(&self, _: &str, _: TextStyle) -> Option<[i32; 2]> {
                None
            }
        }
        let f = compose(&Inputs { battery: battery_item("83%"), ..inputs() }, &NoText);
        assert!(f.battery_text.is_none());
        let plate = f.area(Item::Battery).expect("the glyph stays");
        assert_eq!(plate.width(), 20 + 14);
        assert_eq!(f.battery.unwrap().0.left, plate.left + 7);
    }

    #[test]
    fn the_battery_item_scales_with_the_monitor() {
        let one = frame(&Inputs { battery: battery_item("83%"), ..inputs() });
        let two = frame(&Inputs { dpi: 192, strip_h: scale(37, 192), window_w: 3840, battery: battery_item("83%"), ..inputs() });
        assert_eq!(two.battery.unwrap().0.width(), 2 * one.battery.unwrap().0.width());
        // The Fake text does not scale: only the glyph, the gap and the paddings double.
        assert_eq!(two.area(Item::Battery).unwrap().width(), 2 * (20 + 2 + 14) + 21);
    }

    #[test]
    fn the_network_item_alone_takes_the_far_edge() {
        let f = frame(&Inputs { network: Some(Glyph::NetworkOff), bell: false, clock: String::new(), ..inputs() });
        assert!(f.clock.is_none());
        assert_eq!(f.area(Item::Network).unwrap().right, 1920 - 8);
    }

    #[test]
    fn the_volume_item_alone_takes_the_far_edge() {
        let f = frame(&Inputs { volume: Some(Glyph::Speaker0), bell: false, clock: String::new(), ..inputs() });
        assert!(f.clock.is_none());
        assert_eq!(f.area(Item::Volume).unwrap().right, 1920 - 8);
    }

    #[test]
    fn without_the_bell_the_clock_takes_the_far_edge() {
        let f = frame(&Inputs { bell: false, ..inputs() });
        assert!(f.bell.is_none() && f.area(Item::Bell).is_none());
        assert_eq!(f.area(Item::Clock).unwrap().right, 1920 - 8);
    }

    #[test]
    fn a_long_title_is_cut_before_the_clock() {
        let long = "x".repeat(1000);
        for (window_w, dpi) in [(1920, 96), (1366, 96), (2560, 144), (1280, 120), (3840, 192)] {
            let f = frame(&Inputs { window_w, dpi, title: Some(long.clone()), strip_h: scale(37, dpi), ..inputs() });
            let clock = f.area(Item::Clock).unwrap();
            let title = f.title.expect("a title with room is shown");
            assert!(title.style.max_width.is_some(), "the title is cut by an ellipsis");
            assert_eq!(title.text, long, "the text is untouched; the rasteriser cuts it");
            // The label reaches the group gap before the clock's plate and no further.
            let width = Fake.image(&title.text, title.style).unwrap()[0];
            let ink_end = title.origin[0] as i32 + width - TEXT_PAD;
            assert!(ink_end + scale(PAD_X, dpi) + scale(GROUP_GAP, dpi) <= clock.left, "{window_w}@{dpi}: {ink_end} vs {clock:?}");
        }
    }

    #[test]
    fn a_title_that_would_be_a_stub_is_dropped_and_the_name_stays() {
        let i = Inputs { window_w: 600, title: Some("x".repeat(100)), ..inputs() };
        let mut saw_cut = false;
        let mut saw_dropped = false;
        for w in (200..=1200).step_by(2) {
            let f = frame(&Inputs { window_w: w, ..i.clone() });
            if let (Some(_), Some(t)) = (&f.name, &f.title) {
                saw_cut |= t.style.max_width.is_some();
            }
            saw_dropped |= f.name.is_some() && f.title.is_none();
            if let Some(n) = f.area(Item::AppName) {
                assert!(n.right + GROUP_GAP <= f.area(Item::Clock).unwrap().left, "w {w}: the name reaches the clock");
            }
        }
        assert!(saw_cut && saw_dropped);
    }

    #[test]
    fn a_long_name_is_cut_and_takes_no_title() {
        let f = frame(&Inputs { window_w: 560, name: Some("N".repeat(60)), ..inputs() });
        assert!(f.title.is_none());
        let n = f.name.as_ref().expect("the cut name is shown");
        assert!(n.style.max_width.is_some());
        assert!(f.area(Item::AppName).unwrap().right + GROUP_GAP <= f.area(Item::Clock).unwrap().left);
    }

    #[test]
    fn a_very_narrow_bar_keeps_the_logo() {
        let f = frame(&Inputs { window_w: 200, ..inputs() });
        assert!(f.area(Item::Logo).is_some() && f.name.is_none() && f.title.is_none());
    }

    #[test]
    fn no_front_app_shows_the_logo_alone_on_the_left() {
        let f = frame(&Inputs { name: None, title: Some("ignored".into()), ..inputs() });
        assert!(f.name.is_none() && f.title.is_none());
        assert_eq!(f.areas.iter().map(|a| a.item).collect::<Vec<_>>(), [Item::Logo, Item::Clock, Item::Bell]);
    }

    #[test]
    fn no_title_leaves_the_name_alone() {
        let f = frame(&Inputs { title: None, ..inputs() });
        assert!(f.title.is_none() && f.name.is_some());
    }

    #[test]
    fn the_areas_are_in_the_strip_in_order_and_apart() {
        let f = frame(&inputs());
        let items: Vec<_> = f.areas.iter().map(|a| a.item).collect();
        assert_eq!(items, [Item::Logo, Item::AppName, Item::Clock, Item::Bell]);
        for a in &f.areas {
            assert!(a.rect.top > 0 && a.rect.bottom < 37 && a.rect.left >= 0 && a.rect.right <= 1920, "{a:?}");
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
        let two = frame(&Inputs { dpi: 192, strip_h: scale(37, 192), window_w: 3840, ..inputs() });
        // Fake text does not scale: the logo and bell plates double.
        assert_eq!(two.area(Item::Logo).unwrap().width(), 2 * one.area(Item::Logo).unwrap().width());
        assert_eq!(two.bell.unwrap().width(), 32);
        assert_eq!(two.logo.width(), 36);
    }

    #[test]
    fn the_texts_are_tidied_and_a_repeated_title_is_left_out() {
        assert_eq!(left_text(Some(" Finder "), Some("Docs\r\n- Work\t"), true), (Some("Finder".into()), Some("Docs - Work".into())));
        assert_eq!(left_text(Some("Notepad"), Some("notepad"), true), (Some("Notepad".into()), None));
        assert_eq!(left_text(Some("Finder"), Some("Docs"), false), (Some("Finder".into()), None));
        assert_eq!(left_text(Some("Finder"), Some("  "), true), (Some("Finder".into()), None));
        assert_eq!(left_text(Some(" "), Some("Docs"), true), (None, None), "no name, no title");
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
        assert_eq!([st.name.weight, st.text.weight], [Weight::Semibold, Weight::Regular]);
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

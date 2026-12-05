//! The content of the three islands as pure layout (docs/shell-design.md 6.4 and 12a, `visual-design.md` §2).
//!
//! ```text
//! left island                                      centre island
//! ( dbb   Finder   Documents - Projects… )   ...   ( Fri 4 Dec 21:42   [bell] )
//!   mono  name     title (70 %, ellipsis)            clock              notification icon
//! ```
//!
//! [`compose`] turns the texts and the strip size into a [`Frame`]: the glass pieces, one label per text, the bell box and
//! the click areas, all in window pixels. Text widths come from a [`Measure`] (GDI in the shell, a fake in the tests), so
//! the island widths follow the text and the title is cut by an ellipsis before it reaches the centre island.
//!
//! The right island has no items before M3 and is not drawn.

use dbb_win::text::{TextStyle, Weight};

use super::{islands_px, Piece, Rect};
use crate::bar::scale;

/// Transparent pixels `dbb_win::text` adds on every side of a label image.
pub const TEXT_PAD: i32 = 2;

// Design sizes at 100 % (`shell-design.md` 12a: padding 14 px, item gap 10 px).
const PAD_X: i32 = 14;
const GAP: i32 = 10;
/// The hover plate reaches this far past an item on each side.
const PLATE_PAD_X: i32 = 4;
/// Space between a plate and the top and bottom of its island.
const PLATE_INSET_Y: i32 = 4;
const TEXT_PX: i32 = 13;
const MONOGRAM_PX: i32 = 14;
/// The smallest text of the bar at any `ui.scale`.
pub const MIN_TEXT_PX: i32 = 12;
const BELL_PX: i32 = 16;
/// The smallest gap between the left and the centre island.
const ISLAND_GAP: i32 = 12;
/// A title narrower than this is dropped instead of cut; the same for the app name.
const MIN_TITLE: i32 = 48;
const MIN_NAME: i32 = 40;

/// What the user can point at.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Item {
    Monogram,
    AppName,
    Clock,
    Bell,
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
    /// The reserved strip, `top_bar.height_px` at this scale.
    pub strip_h: i32,
    pub dpi: u32,
    /// The front app of this monitor; `None`: only the monogram.
    pub name: Option<String>,
    /// Its window title; `None` when `top_bar.window_title` is off or the title adds nothing.
    pub title: Option<String>,
    pub clock: String,
    /// `top_bar.notification_icon`.
    pub bell: bool,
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
    /// The glass: left island, centre island (right island: M3).
    pub pieces: Vec<Piece>,
    pub monogram: Option<Label>,
    pub name: Option<Label>,
    pub title: Option<Label>,
    pub clock: Option<Label>,
    /// The bell glyph's box (a square), window pixels.
    pub bell: Option<Rect>,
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

/// The name and the title the left island shows for a front app: both trimmed, control characters and runs of blanks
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

/// The text styles of the bar at `dpi`: Bold monogram, Semibold app name, Regular title and clock. Text follows the
/// scale but never gets smaller than [`MIN_TEXT_PX`]: below that the glyphs are not readable (the islands grow
/// instead, see [`min_strip_h`]).
pub struct Styles {
    pub mono: TextStyle,
    pub name: TextStyle,
    pub text: TextStyle,
}

pub fn styles(dpi: u32) -> Styles {
    let px = |base: i32| scale(base, dpi).max(MIN_TEXT_PX) as u32;
    Styles {
        mono: TextStyle::new(px(MONOGRAM_PX), Weight::Bold),
        name: TextStyle::semibold(px(TEXT_PX)),
        text: TextStyle::regular(px(TEXT_PX)),
    }
}

/// The thinnest strip whose islands still hold the text: the top inset, the ink height of the tallest line (from the
/// measured images, so it follows the face) and the plate inset above and below. `top_bar.height_px` at this scale is
/// used when it is more.
pub fn min_strip_h(dpi: u32, measure: &dyn Measure) -> i32 {
    let st = styles(dpi);
    let ink = [("dbb", st.mono), ("Ag", st.name), ("Ag", st.text)]
        .into_iter()
        .filter_map(|(t, style)| measure.image(t, style))
        .map(|img| img[1] - 2 * TEXT_PAD)
        .max()
        .unwrap_or(0);
    scale(super::TOP_INSET, dpi) + ink + 2 * scale(PLATE_INSET_Y, dpi)
}

/// Lays out the islands and their content.
pub fn compose(i: &Inputs, measure: &dyn Measure) -> Frame {
    let s = |px: i32| scale(px, i.dpi);
    let top = s(super::TOP_INSET).min(i.strip_h);
    let h = i.strip_h - top;
    let side = s(super::SIDE_INSET);
    let (pad, gap) = (s(PAD_X), s(GAP));
    let Styles { mono: mono_style, name: name_style, text: text_style } = styles(i.dpi);
    let bell_px = s(BELL_PX);

    // --- centre island: clock and bell -------------------------------------------------------------------------
    let clock = place(measure, &i.clock, text_style);
    let clock_w = clock.as_ref().map_or(0, |c| c.ink_w);
    let mut centre_w = 2 * pad + clock_w;
    if i.bell {
        centre_w += if clock.is_some() { gap } else { 0 } + bell_px;
    }
    let centre_left = (i.window_w - centre_w) / 2;
    let limit = centre_left - s(ISLAND_GAP);

    // --- left island: monogram, app name, title -----------------------------------------------------------------
    let mono = place(measure, "dbb", mono_style);
    let mono_w = mono.as_ref().map_or(0, |m| m.ink_w);
    let left_x = side;
    let max_w = (limit - left_x).max(0);
    let room = max_w - 2 * pad - mono_w;
    let (name_text, title_text) = fit_texts(measure, i.name.as_deref(), i.title.as_deref(), name_style, text_style, room, gap, s(MIN_NAME), s(MIN_TITLE));
    let mut left_w = 2 * pad + mono_w;
    if let Some((_, p, _)) = &name_text {
        left_w += gap + p.ink_w;
    }
    if let Some((_, p, _)) = &title_text {
        left_w += gap + p.ink_w;
    }

    let pieces = islands_px(i.window_w, i.strip_h, i.dpi, left_w, centre_w, None);
    let (bottom, plate_inset) = (top + h, s(PLATE_INSET_Y).min(h / 4));
    let plate = |x: i32, w: i32| Rect { left: x - s(PLATE_PAD_X), top: top + plate_inset, right: x + w + s(PLATE_PAD_X), bottom: bottom - plate_inset };
    let label_at = |x: i32, p: &Placed, text: &str, style: TextStyle, opacity: f32| Label {
        text: text.to_string(),
        style,
        origin: [(x - TEXT_PAD) as f32, (top + (h - p.img[1]) / 2) as f32],
        opacity,
    };

    let mut areas = Vec::new();
    let mut x = left_x + pad;
    let monogram = mono.as_ref().map(|m| {
        areas.push(Area { item: Item::Monogram, rect: plate(x, m.ink_w) });
        label_at(x, m, "dbb", mono_style, 1.0)
    });
    x += mono_w + gap;
    let name = name_text.map(|(text, p, style)| {
        areas.push(Area { item: Item::AppName, rect: plate(x, p.ink_w) });
        let l = label_at(x, &p, &text, style, 1.0);
        x += p.ink_w + gap;
        l
    });
    let title = title_text.map(|(text, p, style)| label_at(x, &p, &text, style, super::style::TITLE_OPACITY));

    let mut cx = centre_left + pad;
    let clock_label = clock.as_ref().map(|c| {
        areas.push(Area { item: Item::Clock, rect: plate(cx, c.ink_w) });
        let l = label_at(cx, c, &i.clock, text_style, 1.0);
        cx += c.ink_w + gap;
        l
    });
    let bell = i.bell.then(|| {
        let at = top + (h - bell_px) / 2;
        areas.push(Area { item: Item::Bell, rect: plate(cx, bell_px) });
        Rect { left: cx, top: at, right: cx + bell_px, bottom: at + bell_px }
    });

    Frame { pieces, monogram, name, title, clock: clock_label, bell, areas }
}

/// A fitted text: the text, its measure at the width it gets, and the style that cuts it.
type Fitted = Option<(String, Placed, TextStyle)>;

/// Decides what the left island shows in `room` pixels after the monogram: both texts whole, the title cut (or
/// dropped when too little is left), or the name cut (or dropped).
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
        }
    }

    fn frame(i: &Inputs) -> Frame {
        compose(i, &Fake)
    }

    #[test]
    fn the_left_island_fits_its_content() {
        let f = frame(&inputs());
        // pad 14 + "dbb" 21 + gap 10 + "Finder" 42 + gap 10 + "Documents" 63 + pad 14
        assert_eq!(f.pieces[0].rect.width(), 14 + 21 + 10 + 42 + 10 + 63 + 14);
        assert_eq!(f.pieces[0].rect.left, 6);
        let (m, n, t) = (f.monogram.unwrap(), f.name.unwrap(), f.title.unwrap());
        // Ink starts after the padding; the label image starts 2 px before its ink.
        assert_eq!((m.origin[0], n.origin[0], t.origin[0]), (6.0 + 14.0 - 2.0, 6.0 + 14.0 + 21.0 + 10.0 - 2.0, 6.0 + 14.0 + 21.0 + 10.0 + 42.0 + 10.0 - 2.0));
        assert_eq!(t.opacity, super::super::style::TITLE_OPACITY);
        assert!(t.style.max_width.is_none(), "a title that fits is not cut");
        // Centred vertically in the 32 px island: (32 - 21) / 2 below its top.
        assert_eq!(m.origin[1], 5.0 + 5.0);
    }

    #[test]
    fn the_centre_island_holds_the_clock_and_the_bell() {
        let f = frame(&inputs());
        // pad 14 + 15 chars * 7 + gap 10 + bell 16 + pad 14
        let w = 14 + 105 + 10 + 16 + 14;
        assert_eq!(f.pieces[1].rect.width(), w);
        assert_eq!(f.pieces[1].rect.left, (1920 - w) / 2);
        let bell = f.bell.unwrap();
        assert_eq!((bell.width(), bell.height()), (16, 16));
        assert_eq!(bell.left, f.pieces[1].rect.left + 14 + 105 + 10);
        assert_eq!(bell.top, 5 + (32 - 16) / 2);
        assert!(bell.right + 14 == f.pieces[1].rect.right);
    }

    #[test]
    fn without_the_bell_the_centre_island_is_narrower() {
        let f = frame(&Inputs { bell: false, ..inputs() });
        assert_eq!(f.pieces[1].rect.width(), 14 + 105 + 14);
        assert!(f.bell.is_none() && f.area(Item::Bell).is_none());
    }

    #[test]
    fn the_right_island_is_not_drawn() {
        assert_eq!(frame(&inputs()).pieces.len(), 2);
    }

    #[test]
    fn a_long_title_is_cut_before_the_centre_island() {
        let long = "x".repeat(400);
        for (window_w, dpi) in [(1920, 96), (1366, 96), (2560, 144), (1280, 120), (3840, 192)] {
            let f = frame(&Inputs { window_w, dpi, title: Some(long.clone()), strip_h: scale(37, dpi), ..inputs() });
            let (left, centre) = (f.pieces[0].rect, f.pieces[1].rect);
            assert!(left.right + scale(ISLAND_GAP, dpi) <= centre.left, "{window_w}@{dpi}: {left:?} {centre:?}");
            let title = f.title.expect("a title with room is shown");
            assert!(title.style.max_width.is_some(), "the title is cut by an ellipsis");
            assert_eq!(title.text, long, "the text is untouched; the rasteriser cuts it");
            // The label reaches the island's padding and no further.
            let width = Fake.image(&title.text, title.style).unwrap()[0];
            assert!(title.origin[0] as i32 + width <= left.right - scale(PAD_X, dpi) + TEXT_PAD, "{window_w}@{dpi}");
        }
    }

    #[test]
    fn a_title_that_would_be_a_stub_is_dropped_and_the_name_stays() {
        // Room for the name but less than the minimum title after it.
        let i = Inputs { window_w: 600, title: Some("x".repeat(100)), ..inputs() };
        let narrow = |w: i32| frame(&Inputs { window_w: w, ..i.clone() });
        let mut saw_cut = false;
        let mut saw_dropped = false;
        for w in (200..=1200).step_by(2) {
            let f = narrow(w);
            let (left, centre) = (f.pieces[0].rect, f.pieces[1].rect);
            assert!(left.right + ISLAND_GAP <= centre.left || f.name.is_none(), "w {w}: the left island reaches the centre");
            if let (Some(_), Some(t)) = (&f.name, &f.title) {
                saw_cut |= t.style.max_width.is_some();
            }
            saw_dropped |= f.name.is_some() && f.title.is_none();
        }
        assert!(saw_cut && saw_dropped);
    }

    #[test]
    fn a_long_name_is_cut_and_takes_no_title() {
        let i = Inputs { window_w: 560, name: Some("N".repeat(60)), ..inputs() };
        let f = frame(&i);
        assert!(f.title.is_none());
        let n = f.name.expect("the cut name is shown");
        assert!(n.style.max_width.is_some());
        assert!(f.pieces[0].rect.right + ISLAND_GAP <= f.pieces[1].rect.left);
    }

    #[test]
    fn a_very_narrow_bar_keeps_the_monogram() {
        let f = frame(&Inputs { window_w: 200, ..inputs() });
        assert!(f.monogram.is_some() && f.name.is_none() && f.title.is_none());
        assert_eq!(f.pieces[0].rect.width(), 14 + 21 + 14);
    }

    #[test]
    fn no_front_app_shows_the_monogram_alone() {
        let f = frame(&Inputs { name: None, title: Some("ignored".into()), ..inputs() });
        assert!(f.name.is_none() && f.title.is_none());
        assert_eq!(f.pieces[0].rect.width(), 14 + 21 + 14);
        assert_eq!(f.areas.iter().map(|a| a.item).collect::<Vec<_>>(), [Item::Monogram, Item::Clock, Item::Bell]);
    }

    #[test]
    fn no_title_leaves_the_name_alone() {
        let f = frame(&Inputs { title: None, ..inputs() });
        assert!(f.title.is_none());
        assert_eq!(f.pieces[0].rect.width(), 14 + 21 + 10 + 42 + 14);
    }

    #[test]
    fn the_areas_are_inside_their_islands_in_order_and_apart() {
        let f = frame(&inputs());
        let [left, centre] = [f.pieces[0].rect, f.pieces[1].rect];
        let items: Vec<_> = f.areas.iter().map(|a| a.item).collect();
        assert_eq!(items, [Item::Monogram, Item::AppName, Item::Clock, Item::Bell]);
        for a in &f.areas {
            let island = if matches!(a.item, Item::Monogram | Item::AppName) { left } else { centre };
            assert!(a.rect.left >= island.left && a.rect.right <= island.right, "{a:?} in {island:?}");
            assert!(a.rect.top > island.top && a.rect.bottom < island.bottom);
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
        for item in [Item::Monogram, Item::AppName, Item::Clock, Item::Bell] {
            let (x, y) = centre(item);
            assert_eq!(f.item_at(x, y), Some(item));
        }
        let name = f.area(Item::AppName).unwrap();
        // The title is not clickable.
        assert_eq!(f.item_at(name.right + 30, 20), None);
        assert_eq!(f.item_at(name.left, 3), None, "above the plate");
        assert_eq!(f.item_at(-1, 20), None);
    }

    #[test]
    fn the_layout_scales_with_the_monitor() {
        let one = frame(&inputs());
        let two = frame(&Inputs { dpi: 192, strip_h: scale(37, 192), window_w: 3840, ..inputs() });
        // Fake text does not scale, so compare the padding: 28 px instead of 14 on each side of the left island.
        let grow = two.pieces[0].rect.width() - one.pieces[0].rect.width();
        assert_eq!(grow, 2 * 14 + 2 * 10, "pads and gaps double, text does not");
        assert_eq!(two.pieces[0].rect.height(), 2 * 32);
        assert_eq!(two.bell.unwrap().width(), 32);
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
        // ui.scale 0.5 .. 1 on a 100 % monitor, then big monitors.
        for dpi in [24, 48, 72] {
            let st = styles(dpi);
            assert_eq!([st.mono.px, st.name.px, st.text.px], [12, 12, 12], "dpi {dpi}");
        }
        let full = styles(96);
        assert_eq!([full.mono.px, full.name.px, full.text.px], [14, 13, 13]);
        let big = styles(192);
        assert_eq!([big.mono.px, big.name.px, big.text.px], [28, 26, 26]);
        let st = styles(96);
        assert_eq!([st.mono.weight, st.name.weight, st.text.weight], [Weight::Bold, Weight::Semibold, Weight::Regular]);
    }

    #[test]
    fn the_strip_grows_to_hold_text_that_cannot_shrink() {
        // Fake images are 21 tall: 17 of ink. At 100 %: inset 5 + 17 + 2 * 4 = 30, under the 37 of the setting.
        assert_eq!(min_strip_h(96, &Fake), 30);
        // At 50 % the setting gives 19 but the text still needs 3 + 17 + 2 * 2.
        assert_eq!(min_strip_h(48, &Fake), 3 + 17 + 4);
        assert!(min_strip_h(48, &Fake) > scale(37, 48));
        // Nothing measurable: only the insets.
        struct Nothing;
        impl Measure for Nothing {
            fn image(&self, _: &str, _: TextStyle) -> Option<[i32; 2]> {
                None
            }
        }
        assert_eq!(min_strip_h(96, &Nothing), 5 + 8);
    }

    #[test]
    fn a_failed_measure_leaves_the_text_out_not_the_island() {
        struct Nothing;
        impl Measure for Nothing {
            fn image(&self, _: &str, _: TextStyle) -> Option<[i32; 2]> {
                None
            }
        }
        let f = compose(&inputs(), &Nothing);
        assert_eq!(f.pieces.len(), 2);
        assert!(f.monogram.is_none() && f.clock.is_none());
        assert!(f.bell.is_some());
    }
}

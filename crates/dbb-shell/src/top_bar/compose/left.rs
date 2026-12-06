//! The clock in the middle and the left group: the app name and the window title after the logo.

use dbb_win::text::TextStyle;

use super::fit::fit_texts;
use super::{
    place, reserved_ink_w, Area, Geo, Inputs, Item, Label, Measure, Styles, MIN_NAME, MIN_TITLE,
};
use crate::bar::Rect;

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

/// The clock, centred on the bar; left out when the logo would crowd it. Returns its plate and its label.
pub(super) fn centre_clock(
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
pub(super) fn left_texts(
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
        g.label_at(x, &p, &text, style, crate::top_bar::style::TITLE_OPACITY)
    });
    (name, title, app_island)
}

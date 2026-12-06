//! The right group's cursor and the fitting of the left texts before the clock.

use dbb_win::text::TextStyle;

use super::{cut, place, Measure, Placed};

/// The right group's edge as it fills from the screen edge inwards: it never goes below `floor` (the clock, or the logo when
/// there is no clock), and the first item that does not fit closes it, so nothing after it is placed.
pub(super) struct Cursor {
    pub(super) right: i32,
    pub(super) floor: i32,
    pub(super) open: bool,
}

impl Cursor {
    /// The left edge of an item `width` wide put next to what is placed, or `None` when it does not fit.
    pub(super) fn take(&mut self, width: i32) -> Option<i32> {
        if !self.open || self.right - width < self.floor {
            self.open = false;
            return None;
        }
        self.right -= width;
        Some(self.right)
    }

    /// The room left (0 once an item did not fit).
    pub(super) fn room(&self) -> i32 {
        if self.open {
            (self.right - self.floor).max(0)
        } else {
            0
        }
    }
}

/// A fitted text: the text, its measure at the width it gets, and the style that cuts it.
pub(super) type Fitted = Option<(String, Placed, TextStyle)>;

/// Decides what the left group shows in `room` pixels after the logo: both texts whole, the title cut (or dropped
/// when too little is left), or the name cut (or dropped).
#[allow(clippy::too_many_arguments)]
pub(super) fn fit_texts(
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

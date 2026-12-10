//! The status items of the right group: bell, battery, network, volume and display, placed from the screen edge inwards.

use dbb_win::{glyph::Glyph, text::TextStyle};

use super::fit::Cursor;
use super::{
    place, Area, Geo, Inputs, Item, Label, Measure, BATTERY_GAP, BATTERY_PX, BELL_PX, DISPLAY_PX,
    NETWORK_PX, VOLUME_PX,
};
use crate::bar::Rect;

/// What the status items add to the frame (each `None` when it is off or did not fit).
pub(super) struct StatusItems {
    pub(super) bell: Option<Rect>,
    pub(super) battery: Option<(Rect, Glyph)>,
    pub(super) battery_text: Option<Label>,
    pub(super) network: Option<(Rect, Glyph)>,
    pub(super) volume: Option<(Rect, Glyph)>,
    pub(super) display: Option<Rect>,
}

/// The right group, from the edge inwards: bell, battery, network, volume, display. It never reaches the clock (or the logo
/// when there is no clock): an item that does not fit, and every item after it, is left out.
pub(super) fn items(
    i: &Inputs,
    measure: &dyn Measure,
    g: &Geo,
    text_style: TextStyle,
    cur: &mut Cursor,
    areas: &mut Vec<Area>,
) -> StatusItems {
    let bell = i
        .bell
        .then(|| glyph_item(g, cur, areas, Item::Bell, BELL_PX))
        .flatten();
    let (battery, battery_text) = match &i.battery {
        Some(b) => battery_item(g, measure, text_style, cur, areas, b),
        None => (None, None),
    };
    let network = i.network.and_then(|glyph| {
        glyph_item(g, cur, areas, Item::Network, NETWORK_PX).map(|rect| (rect, glyph))
    });
    let volume = i.volume.and_then(|glyph| {
        glyph_item(g, cur, areas, Item::Volume, VOLUME_PX).map(|rect| (rect, glyph))
    });
    // After the volume item: on a narrow bar the display item is the first status item to go.
    let display = i
        .display
        .then(|| glyph_item(g, cur, areas, Item::Display, DISPLAY_PX))
        .flatten();
    StatusItems {
        bell,
        battery,
        battery_text,
        network,
        volume,
        display,
    }
}

/// An item that is one glyph in a plate (`px` at 100 %): its glyph box, or `None` when it does not fit.
fn glyph_item(
    g: &Geo,
    cur: &mut Cursor,
    areas: &mut Vec<Area>,
    item: Item,
    px: i32,
) -> Option<Rect> {
    let px = g.s(px);
    let width = px + 2 * g.pad;
    let left = cur.take(width)?;
    areas.push(Area {
        item,
        rect: g.plate(left, left + width),
    });
    Some(g.glyph_box(left + g.pad, px))
}

/// The battery: its plate wraps the glyph and the percentage (without a measurable text the item is the glyph alone).
fn battery_item(
    g: &Geo,
    measure: &dyn Measure,
    text_style: TextStyle,
    cur: &mut Cursor,
    areas: &mut Vec<Area>,
    b: &crate::battery::Item,
) -> (Option<(Rect, Glyph)>, Option<Label>) {
    let (pad, battery_px) = (g.pad, g.s(BATTERY_PX));
    let text = place(measure, &b.text, text_style);
    let text_w = text.as_ref().map_or(0, |p| p.ink_w + g.s(BATTERY_GAP));
    let width = battery_px + text_w + 2 * pad;
    let Some(left) = cur.take(width) else {
        return (None, None);
    };
    areas.push(Area {
        item: Item::Battery,
        rect: g.plate(left, left + width),
    });
    let label = text.map(|p| {
        g.label_at(
            left + pad + battery_px + g.s(BATTERY_GAP),
            &p,
            &b.text,
            text_style,
            1.0,
        )
    });
    (Some((g.glyph_box(left + pad, battery_px), b.glyph)), label)
}

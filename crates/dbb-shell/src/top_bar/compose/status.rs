//! The status items of the right group: bell, keyboard, battery, network, Bluetooth, volume, display and stats, placed from
//! the screen edge inwards.

use dbb_win::{glyph::Glyph, text::TextStyle};

use super::fit::Cursor;
use super::stats::{self, StatsPlaced};
use super::{
    place, Area, Geo, Inputs, Item, Label, Measure, BATTERY_GAP, BATTERY_PX, BELL_PX, BLUETOOTH_PX,
    DISPLAY_PX, NETWORK_PX, VOLUME_PX,
};
use crate::bar::Rect;

/// What the status items add to the frame (each `None` when it is off or did not fit).
pub(super) struct StatusItems {
    pub(super) bell: Option<Rect>,
    pub(super) keyboard_text: Option<Label>,
    pub(super) battery: Option<(Rect, Glyph)>,
    pub(super) battery_text: Option<Label>,
    pub(super) network: Option<(Rect, Glyph)>,
    pub(super) bluetooth: Option<(Rect, Glyph)>,
    pub(super) volume: Option<(Rect, Glyph)>,
    pub(super) display: Option<Rect>,
    pub(super) stats: Option<StatsPlaced>,
}

impl StatusItems {
    /// At least one status item is on the bar.
    pub(super) fn any(&self) -> bool {
        self.bell.is_some()
            || self.keyboard_text.is_some()
            || self.battery.is_some()
            || self.network.is_some()
            || self.bluetooth.is_some()
            || self.volume.is_some()
            || self.display.is_some()
            || self.stats.is_some()
    }
}

/// The right group, from the edge inwards: bell, keyboard, battery, network, Bluetooth, volume, display, stats. It never
/// reaches the clock (or the logo when there is no clock): an item that does not fit, and every item after it, is left out,
/// so on a narrow bar the stats go first, then the display and the speaker, and the bell stays longest. The tray row and the
/// media item follow stats, further in (`compose::media`).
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
    let keyboard_text = i
        .keyboard
        .as_deref()
        .and_then(|text| keyboard_item(g, measure, text_style, cur, areas, text));
    let (battery, battery_text) = match &i.battery {
        Some(b) => battery_item(g, measure, text_style, cur, areas, b),
        None => (None, None),
    };
    let network = i.network.and_then(|glyph| {
        glyph_item(g, cur, areas, Item::Network, NETWORK_PX).map(|rect| (rect, glyph))
    });
    let bluetooth = i.bluetooth.and_then(|glyph| {
        glyph_item(g, cur, areas, Item::Bluetooth, BLUETOOTH_PX).map(|rect| (rect, glyph))
    });
    let volume = i.volume.and_then(|glyph| {
        glyph_item(g, cur, areas, Item::Volume, VOLUME_PX).map(|rect| (rect, glyph))
    });
    // After the volume item: on a narrow bar the display item is the first of the status items that were there before the
    // stats to go.
    let display = i
        .display
        .then(|| glyph_item(g, cur, areas, Item::Display, DISPLAY_PX))
        .flatten();
    let stats = i
        .stats
        .as_ref()
        .and_then(|s| stats::item(g, measure, text_style, cur, areas, s));
    StatusItems {
        bell,
        keyboard_text,
        battery,
        battery_text,
        network,
        bluetooth,
        volume,
        display,
        stats,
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

/// The keyboard layout: its plate wraps the text. The item is left out when the text cannot be measured or does not fit.
fn keyboard_item(
    g: &Geo,
    measure: &dyn Measure,
    text_style: TextStyle,
    cur: &mut Cursor,
    areas: &mut Vec<Area>,
    text: &str,
) -> Option<Label> {
    let p = place(measure, text, text_style)?;
    let width = p.ink_w + 2 * g.pad;
    let left = cur.take(width)?;
    areas.push(Area {
        item: Item::Keyboard,
        rect: g.plate(left, left + width),
    });
    Some(g.label_at(left + g.pad, &p, text, text_style, 1.0))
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

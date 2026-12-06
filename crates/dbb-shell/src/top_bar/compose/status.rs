//! The status items of the right group: bell, battery, network and volume, placed from the screen edge inwards.

use dbb_win::{glyph::Glyph, text::TextStyle};

use super::fit::Cursor;
use super::{
    place, Area, Geo, Inputs, Item, Label, Measure, BATTERY_GAP, BATTERY_PX, BELL_PX, NETWORK_PX,
    VOLUME_PX,
};
use crate::bar::Rect;

/// What the status items add to the frame (each `None` when it is off or did not fit).
pub(super) struct StatusItems {
    pub(super) bell: Option<Rect>,
    pub(super) battery: Option<(Rect, Glyph)>,
    pub(super) battery_text: Option<Label>,
    pub(super) network: Option<(Rect, Glyph)>,
    pub(super) volume: Option<(Rect, Glyph)>,
}

/// The right group, from the edge inwards: bell, battery, network, volume. It never reaches the clock (or the logo when
/// there is no clock): an item that does not fit, and every item after it, is left out.
pub(super) fn items(
    i: &Inputs,
    measure: &dyn Measure,
    g: &Geo,
    text_style: TextStyle,
    cur: &mut Cursor,
    areas: &mut Vec<Area>,
) -> StatusItems {
    let pad = g.pad;
    let (bell_px, volume_px, network_px, battery_px) = (
        g.s(BELL_PX),
        g.s(VOLUME_PX),
        g.s(NETWORK_PX),
        g.s(BATTERY_PX),
    );
    let bell = i
        .bell
        .then(|| cur.take(bell_px + 2 * pad))
        .flatten()
        .map(|left| {
            areas.push(Area {
                item: Item::Bell,
                rect: g.plate(left, left + bell_px + 2 * pad),
            });
            g.glyph_box(left + pad, bell_px)
        });
    let mut battery_text = None;
    let battery = i.battery.as_ref().and_then(|b| {
        // The percentage is part of the item: its plate wraps the glyph and the text. Without a measurable text the
        // item is the glyph alone.
        let text = place(measure, &b.text, text_style);
        let text_w = text.as_ref().map_or(0, |p| p.ink_w + g.s(BATTERY_GAP));
        let width = battery_px + text_w + 2 * pad;
        let left = cur.take(width)?;
        areas.push(Area {
            item: Item::Battery,
            rect: g.plate(left, left + width),
        });
        if let Some(p) = &text {
            battery_text = Some(g.label_at(
                left + pad + battery_px + g.s(BATTERY_GAP),
                p,
                &b.text,
                text_style,
                1.0,
            ));
        }
        Some((g.glyph_box(left + pad, battery_px), b.glyph))
    });
    let network = i.network.and_then(|glyph| {
        let width = network_px + 2 * pad;
        let left = cur.take(width)?;
        areas.push(Area {
            item: Item::Network,
            rect: g.plate(left, left + width),
        });
        Some((g.glyph_box(left + pad, network_px), glyph))
    });
    let volume = i.volume.and_then(|glyph| {
        let width = volume_px + 2 * pad;
        let left = cur.take(width)?;
        areas.push(Area {
            item: Item::Volume,
            rect: g.plate(left, left + width),
        });
        Some((g.glyph_box(left + pad, volume_px), glyph))
    });
    StatusItems {
        bell,
        battery,
        battery_text,
        network,
        volume,
    }
}

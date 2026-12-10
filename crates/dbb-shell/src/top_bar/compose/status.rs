//! The status items of the right group: bell, battery, network, volume, microphone and display, placed from the screen edge
//! inwards.

use dbb_win::{glyph::Glyph, text::TextStyle};

use super::fit::Cursor;
use super::{
    place, Area, Geo, Inputs, Item, Label, Measure, MicBoxes, BATTERY_GAP, BATTERY_PX, BELL_PX,
    DISPLAY_PX, MIC_DOT_INSET, MIC_DOT_PX, MIC_PX, NETWORK_PX, VOLUME_PX,
};
use crate::bar::Rect;
use crate::microphone::MicView;

/// What the status items add to the frame (each `None` when it is off or did not fit).
pub(super) struct StatusItems {
    pub(super) bell: Option<Rect>,
    pub(super) battery: Option<(Rect, Glyph)>,
    pub(super) battery_text: Option<Label>,
    pub(super) network: Option<(Rect, Glyph)>,
    pub(super) volume: Option<(Rect, Glyph)>,
    pub(super) microphone: Option<MicBoxes>,
    pub(super) display: Option<Rect>,
}

/// The right group, from the edge inwards: bell, battery, network, volume, microphone, display. It never reaches the clock
/// (or the logo when there is no clock): an item that does not fit, and every item after it, is left out. The microphone is
/// next to the speaker, which does not move for it; on a narrow bar it goes after the display item and the tray row, before
/// the speaker.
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
    // Left of the speaker, which stays where it is: the item comes and goes with the call, and only what is left of it shifts.
    let microphone = i.microphone.and_then(|view| mic_item(g, cur, areas, view));
    // After the microphone: on a narrow bar the display item is the first status item to go.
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
        microphone,
        display,
    }
}

/// The microphone: a glyph in a plate, and while an app captures the dot at the glyph's top-right corner (its centre
/// [`MIC_DOT_INSET`] in from both edges of the box).
fn mic_item(g: &Geo, cur: &mut Cursor, areas: &mut Vec<Area>, view: MicView) -> Option<MicBoxes> {
    let glyph = glyph_item(g, cur, areas, Item::Microphone, MIC_PX)?;
    let d = g.s(MIC_DOT_PX);
    let (cx, cy) = (
        glyph.right - g.s(MIC_DOT_INSET),
        glyph.top + g.s(MIC_DOT_INSET),
    );
    let dot = view.dot.then(|| Rect {
        left: cx - d / 2,
        top: cy - d / 2,
        right: cx - d / 2 + d,
        bottom: cy - d / 2 + d,
    });
    Some(MicBoxes {
        glyph,
        kind: view.glyph,
        dot,
    })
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

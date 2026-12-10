//! The glass plates behind single elements of the bar, and the hover plates' insets.

use dbb_config::ItemBackground;

use super::{Frame, Item, PAD_X, PLATE_GLASS_ROOM, PLATE_INSET_Y};
use crate::bar::{scale, Piece, Rect};

/// Whether `item` has its own plate (`top_bar.item_background.*`). `tray` is the chevron's plate only.
pub fn has_plate(b: &ItemBackground, item: Item) -> bool {
    match item {
        Item::Logo => b.windows,
        Item::AppName => b.app,
        Item::Clock => b.clock,
        Item::Bell => b.bell,
        Item::Volume => b.volume,
        Item::Display => b.display,
        Item::Microphone => b.microphone,
        Item::Network => b.network,
        Item::Bluetooth => b.bluetooth,
        Item::Battery => b.battery,
        Item::Keyboard => b.keyboard,
        Item::Stats => b.stats,
        Item::Tray => b.tray,
        // The inline icons and the "more" item get the hover plate only, no glass plate.
        Item::TrayIcon(_) | Item::TrayMore => false,
        // The media item is one plate under its four parts ([`plates`] makes the one piece); each part's ink follows it.
        Item::MediaInfo
        | Item::MediaPrev
        | Item::MediaPlay
        | Item::MediaNext
        | Item::MediaVolume => b.media,
    }
}

/// The space between a plate and the top and bottom of the strip, in window pixels.
pub(super) fn plate_inset_y(strip_h: i32, dpi: u32) -> i32 {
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
    // The media item's plate is one island under cover, text and buttons: the pieces of its parts are not made.
    let island = frame
        .media
        .filter(|_| b.media)
        .map(|m| (Item::MediaInfo, m.island));
    let mut pieces: Vec<(Item, Piece)> = frame
        .areas
        .iter()
        .filter(|a| has_plate(b, a.item) && !is_media(a.item))
        .map(|a| {
            (
                a.item,
                if a.item == Item::AppName {
                    frame.app_island.unwrap_or(a.rect)
                } else {
                    a.rect
                },
            )
        })
        .chain(island)
        .map(|(item, r)| {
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
                item,
                Piece {
                    rect,
                    radius: rect.height() / 2,
                },
            )
        })
        .collect();
    pieces.sort_by_key(|(_, p)| p.rect.left);
    pieces
}

/// One of the parts of the media item.
pub(super) fn is_media(item: Item) -> bool {
    matches!(
        item,
        Item::MediaInfo | Item::MediaPrev | Item::MediaPlay | Item::MediaNext | Item::MediaVolume
    )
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

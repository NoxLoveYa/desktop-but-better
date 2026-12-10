//! The inset of the hover plates and the media item's parts.

use super::{Item, PLATE_INSET_Y};
use crate::bar::scale;

/// The space between a plate and the top and bottom of the strip, in window pixels.
pub(super) fn plate_inset_y(strip_h: i32, dpi: u32) -> i32 {
    scale(PLATE_INSET_Y, dpi).min(strip_h / 4)
}

/// One of the parts of the media item.
pub(super) fn is_media(item: Item) -> bool {
    matches!(
        item,
        Item::MediaInfo | Item::MediaPrev | Item::MediaPlay | Item::MediaNext | Item::MediaVolume
    )
}

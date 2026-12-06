//! The media item moved sideways: it follows the tray row's edge while the row moves (`tray_motion::Motion::neighbour_shift`).

use super::{Area, Frame, Item, MediaBoxes};
use crate::bar::Rect;

fn by(r: Rect, dx: i32) -> Rect {
    Rect {
        left: r.left + dx,
        right: r.right + dx,
        ..r
    }
}

fn is_media(item: Item) -> bool {
    matches!(
        item,
        Item::MediaInfo | Item::MediaPrev | Item::MediaPlay | Item::MediaNext
    )
}

impl Frame {
    /// The frame with the media item (its boxes, texts and click areas) `dx` pixels to the right (to the left when
    /// negative). The item is the only part of the right group left of the tray row; the clock, the window title and
    /// everything right of the row stay where they are.
    pub fn media_shifted(&self, dx: i32) -> Frame {
        if dx == 0 {
            return self.clone();
        }
        let mut f = self.clone();
        f.media = self.media.map(|m| MediaBoxes {
            cover: m.cover.map(|r| by(r, dx)),
            prev: m.prev.map(|r| by(r, dx)),
            play: by(m.play, dx),
            next: m.next.map(|r| by(r, dx)),
            island: by(m.island, dx),
            ..m
        });
        for label in [&mut f.media_title, &mut f.media_artist]
            .into_iter()
            .flatten()
        {
            label.origin[0] += dx as f32;
        }
        for a in f.areas.iter_mut().filter(|a| is_media(a.item)) {
            *a = Area {
                rect: by(a.rect, dx),
                ..*a
            };
        }
        f.areas.sort_by_key(|a| a.rect.left);
        f
    }
}

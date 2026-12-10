//! What each image slot of the Sound popover holds, so a glyph or an icon is uploaded only when it changed.

use std::sync::Arc;

use dbb_glass::Alpha;
use dbb_win::glyph::{self, Glyph};

use crate::apps::icons::{self, IconImage};
use crate::apps::launch::Target;
use crate::glass_window::GlassWindow;

enum Pic {
    Glyph(Glyph, u32),
    Icon(Arc<IconImage>),
}

impl Pic {
    fn same(&self, other: &Pic) -> bool {
        match (self, other) {
            (Pic::Glyph(a, x), Pic::Glyph(b, y)) => a == b && x == y,
            (Pic::Icon(a), Pic::Icon(b)) => Arc::ptr_eq(a, b),
            _ => false,
        }
    }
}

#[derive(Default)]
pub struct Pics {
    slots: Vec<Option<Pic>>,
}

impl Pics {
    fn is(&self, slot: usize, want: &Pic) -> bool {
        self.slots
            .get(slot)
            .and_then(Option::as_ref)
            .is_some_and(|p| p.same(want))
    }

    fn set(&mut self, slot: usize, pic: Pic) {
        if self.slots.len() <= slot {
            self.slots.resize_with(slot + 1, || None);
        }
        self.slots[slot] = Some(pic);
    }

    /// Glyph `g` at `side` px in `slot`; `false` when it could not be made.
    pub fn glyph(&mut self, win: &mut GlassWindow, slot: usize, g: Glyph, side: u32) -> bool {
        let want = Pic::Glyph(g, side);
        if self.is(slot, &want) {
            return true;
        }
        let Some(img) = glyph::rasterize(g, side) else {
            return false;
        };
        match win.set_image(slot, &img.rgba, side, side, Alpha::Straight) {
            Ok(()) => {
                self.set(slot, want);
                true
            }
            Err(e) => {
                log::warn!("volume popover: glyph {g:?}: {e}");
                false
            }
        }
    }

    /// The app icon of `target` at `side` px in `slot`: its size when it is ready (the icon worker answers through
    /// `time_changed`), `None` while it is not.
    pub fn icon(
        &mut self,
        win: &mut GlassWindow,
        slot: usize,
        target: &Target,
        side: u32,
    ) -> Option<(u32, u32)> {
        let img = icons::shared().borrow_mut().get(target, side)?;
        let want = Pic::Icon(img.clone());
        if !self.is(slot, &want) {
            match win.set_image(slot, &img.rgba, img.w, img.h, Alpha::Premultiplied) {
                Ok(_) => self.set(slot, want),
                Err(e) => {
                    log::warn!("volume popover: app icon: {e}");
                    return None;
                }
            }
        }
        Some((img.w, img.h))
    }
}

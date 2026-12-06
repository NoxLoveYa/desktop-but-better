//! The images of the media popover: what each image slot holds, and the cover, the app icon or the note in a box.

use std::sync::Arc;

use dbb_glass::Alpha;
use dbb_win::glyph::{self, Glyph};
use dbb_win::media::Image;

use super::paint::{centred, solid, Ink};
use super::Media;
use crate::apps::icons::{IconCache, IconImage, Notify};
use crate::apps::launch::Target as AppTarget;
use crate::glass_window::GlassWindow;
use crate::menu::style::{faded, px};
use crate::popover::{IRect, WM_APP_POPOVER_TIME, Z_ICON, Z_MARK};

/// What an image slot holds, to upload only what changed.
pub enum Pic {
    Glyph(Glyph, u32),
    Cover(u64, u32),
    Icon(Arc<IconImage>),
}

impl Pic {
    pub(super) fn same(&self, other: &Pic) -> bool {
        match (self, other) {
            (Pic::Glyph(a, x), Pic::Glyph(b, y)) => a == b && x == y,
            (Pic::Cover(a, x), Pic::Cover(b, y)) => a == b && x == y,
            (Pic::Icon(a), Pic::Icon(b)) => Arc::ptr_eq(a, b),
            _ => false,
        }
    }
}

/// What one paint shares: where the glass is in the window, the colours, and the target that has the plate.
#[derive(Clone, Copy)]

/// What stands in the box of a cover: the cover, else the app's icon, else the note.
pub(super) struct Art<'a> {
    pub(super) rect: IRect,
    /// The corner radius at 100 % scale.
    pub(super) radius: i32,
    /// A plate (8 % ink) under it.
    pub(super) plate: Option<usize>,
    pub(super) cover: Option<(u64, &'a Image)>,
    pub(super) icon: Option<&'a AppTarget>,
    pub(super) icon_px: i32,
    pub(super) note_px: i32,
    pub(super) quad: usize,
    pub(super) image: usize,
}

impl Media {
    /// A cover, else an app icon, else the note, in the box of `art`.
    pub(super) fn paint_art(&mut self, win: &mut GlassWindow, ink: Ink, art: Art<'_>) {
        let r = art.rect;
        let radius = px(art.radius, self.dpi) as f32;
        if let Some(bg) = art.plate {
            win.set_quad(
                bg,
                solid(Z_MARK, ink.at(r), radius, faded(ink.pal.text, 0.08), None),
            );
        }
        let white = [1.0; 4];
        if let Some((hash, image)) = art.cover {
            if self.cover_pic(win, art.image, hash, image) {
                win.set_quad(
                    art.quad,
                    solid(Z_ICON, ink.at(r), radius, white, Some(art.image)),
                );
                return;
            }
        }
        let icon_px = px(art.icon_px, self.dpi).max(1) as u32;
        if let Some((w, h)) = art
            .icon
            .and_then(|t| self.icon_pic(win, art.image, t, icon_px))
        {
            let rect = centred(ink.origin, r.centre(), w as f32, h as f32);
            win.set_quad(art.quad, solid(Z_ICON, rect, 0.0, white, Some(art.image)));
            return;
        }
        let note = px(art.note_px, self.dpi).max(1) as u32;
        if self.glyph_pic(win, art.image, Glyph::MusicNote, note) {
            let rect = centred(ink.origin, r.centre(), note as f32, note as f32);
            win.set_quad(
                art.quad,
                solid(Z_ICON, rect, 0.0, ink.pal.dim, Some(art.image)),
            );
        } else {
            win.clear_quad(art.quad);
        }
    }

    pub(super) fn pic_is(&self, slot: usize, want: &Pic) -> bool {
        self.pics
            .get(slot)
            .and_then(Option::as_ref)
            .is_some_and(|p| p.same(want))
    }

    pub(super) fn set_pic(&mut self, slot: usize, pic: Pic) {
        if self.pics.len() <= slot {
            self.pics.resize_with(slot + 1, || None);
        }
        self.pics[slot] = Some(pic);
    }

    pub(super) fn glyph_pic(
        &mut self,
        win: &mut GlassWindow,
        slot: usize,
        g: Glyph,
        side: u32,
    ) -> bool {
        let want = Pic::Glyph(g, side);
        if self.pic_is(slot, &want) {
            return true;
        }
        let Some(img) = glyph::rasterize(g, side) else {
            return false;
        };
        match win.set_image(slot, &img.rgba, side, side, Alpha::Straight) {
            Ok(()) => self.set_pic(slot, want),
            Err(e) => {
                log::warn!("media popover: glyph {g:?}: {e}");
                return false;
            }
        }
        true
    }

    pub(super) fn cover_pic(
        &mut self,
        win: &mut GlassWindow,
        slot: usize,
        hash: u64,
        image: &Image,
    ) -> bool {
        let want = Pic::Cover(hash, image.size);
        if self.pic_is(slot, &want) {
            return true;
        }
        match win.set_image(
            slot,
            &image.rgba,
            image.size,
            image.size,
            Alpha::Premultiplied,
        ) {
            Ok(()) => self.set_pic(slot, want),
            Err(e) => {
                log::warn!("media popover: cover: {e}");
                return false;
            }
        }
        true
    }

    /// The app icon at `side` px into `slot`; its size when it is ready (the worker answers with `time_changed`).
    pub(super) fn icon_pic(
        &mut self,
        win: &mut GlassWindow,
        slot: usize,
        target: &AppTarget,
        side: u32,
    ) -> Option<(u32, u32)> {
        let cache = self.icons.get_or_insert_with(|| {
            IconCache::new(Notify {
                hwnd: crate::msgs::app_hwnd(),
                msg: WM_APP_POPOVER_TIME,
            })
        });
        let img = cache.get(target, side)?;
        let want = Pic::Icon(img.clone());
        if !self.pic_is(slot, &want) {
            match win.set_image(slot, &img.rgba, img.w, img.h, Alpha::Premultiplied) {
                Ok(()) => self.set_pic(slot, want),
                Err(e) => {
                    log::warn!("media popover: icon: {e}");
                    return None;
                }
            }
        }
        Some((img.w, img.h))
    }
}

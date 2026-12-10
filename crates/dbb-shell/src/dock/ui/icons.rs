//! `impl View`: the items, the bounce and the icon images of a dock.

use std::collections::HashSet;

use dbb_glass::Alpha;
use dbb_win::glyph::{self, Glyph};

use super::shared::{icon_request_px, Shared};
use super::{anim_id, View, BOUNCE, PRESS, SCALE, SHIFT};
use crate::anim::Anim;
use crate::apps::icons::Asker;
use crate::bar::window::BarWindow;
use crate::dock::items::{self, Item, Slot};
use crate::dock::render::{self};
use crate::glass_window::GlassWindow;

impl View {
    // --- items ---------------------------------------------------------------------------------------------------

    /// Takes the shared items (`Shared::rebuild`, built once for all docks). `true` when they differ from this dock's.
    pub(super) fn sync_items(&mut self, sh: &Shared) -> bool {
        // After a drop on another dock the pins of this one's settings are the old order.
        if self.settings.pinned != sh.settings.pinned {
            self.settings.pinned = sh.settings.pinned.clone();
        }
        if sh.slots == self.slots {
            return false;
        }
        let new = sh.slots.clone();
        let keys = |s: &[Slot]| {
            s.iter()
                .map(|s| s.item().map(|i| i.key.clone()))
                .collect::<Vec<_>>()
        };
        if log::log_enabled!(log::Level::Debug) {
            let line = new
                .iter()
                .map(|s| match s.item() {
                    Some(i) => format!(
                        "{}{}{}",
                        i.key,
                        if i.pinned { " [pin]" } else { "" },
                        if i.running() { " [run]" } else { "" }
                    ),
                    None => "|".to_string(),
                })
                .collect::<Vec<_>>()
                .join(", ");
            log::debug!("dock items: {line}");
        }
        let reordered = keys(&new) != keys(&self.slots);
        let keep: HashSet<u64> = new.iter().filter_map(Slot::item).map(Item::hash).collect();
        for gone in self
            .slots
            .iter()
            .filter_map(Slot::item)
            .filter(|i| !keep.contains(&i.hash()))
        {
            for kind in [SCALE, PRESS, BOUNCE, SHIFT] {
                self.animator.cancel(anim_id(gone.hash(), kind));
            }
            self.bouncing.remove(&gone.hash());
        }
        self.kinds = new.iter().map(Slot::kind).collect();
        let lead_changed = items::lead(&self.slots) != items::lead(&new);
        self.slots = new;
        // A drag goes on while the pinned icons are the ones it began with, at the same slots (a running app may come
        // and go after the divider); any other change, the Start button included, ends it where it stands.
        if self
            .drag
            .as_ref()
            .is_some_and(|d| lead_changed || d.keys != self.pinned_keys())
        {
            self.state.cancel_drag();
            self.end_drag(false);
        }
        if reordered {
            // Indices point at other icons now.
            self.state.items_changed();
            self.images_stale = true;
            self.label = None;
            self.target_a.clear();
        }
        self.sync_bounce(sh.settings.bounce);
        true
    }

    /// Starts the bounce of icons that started launching and ends it for those that stopped. `bounce` is `dock.bounce`:
    /// off, no new bounce starts (one that runs ends with the app's start, as before).
    fn sync_bounce(&mut self, bounce: bool) {
        for it in self.slots.iter().filter_map(Slot::item) {
            let h = it.hash();
            if it.starting() {
                if bounce && self.bouncing.insert(h) {
                    self.animator.start(anim_id(h, BOUNCE), Anim::bounce());
                }
            } else if self.bouncing.remove(&h) {
                self.animator.cancel(anim_id(h, BOUNCE));
            }
        }
    }

    /// The apps (or the pins) changed: take the shared items and, when the window's size changed, place it again.
    pub(super) fn apps_changed(&mut self, sh: &mut Shared, bar: &mut BarWindow) {
        let changed = self.sync_items(sh);
        crate::trace::step("dock sync items");
        if !changed {
            return;
        }
        // A drag the new items ended no longer holds the dock.
        self.sync_hold(bar);
        let Some(strip) = self.strip else { return };
        // The item count decides the width: a new window size is a new placement; anything else (foreground,
        // attention, a window more) only redraws.
        let before = self.geom.map(|g| g.metrics);
        self.update_geometry(strip.width());
        if self.geom.map(|g| g.metrics) == before {
            self.refresh_content(sh, bar);
        } else {
            self.replace(sh, bar);
            crate::trace::step("dock place");
        }
    }

    // --- icons ---------------------------------------------------------------------------------------------------

    /// Sets the icons the glass lacks from the shared cache. The cache keeps the sizes of all docks (`DockUi::retain_icons`).
    pub(super) fn ensure_images(&mut self, sh: &mut Shared, glass: &mut GlassWindow) {
        let Some(g) = self.geom else { return };
        let px = icon_request_px(&g);
        if px != self.icon_px {
            self.icon_px = px;
            self.images_stale = true;
        }
        if self.images_stale {
            for i in 0..self.has_image.len().max(self.slots.len()) {
                glass.clear_image(i);
            }
            self.has_image.clear();
            self.images_stale = false;
            crate::trace::step("dock icons clear");
        }
        self.has_image.resize(self.slots.len(), false);
        for (i, slot) in self.slots.iter().enumerate() {
            let (Slot::Item(item), false) = (slot, self.has_image[i]) else {
                continue;
            };
            if item.is_start() {
                // Our own glyph, not an icon of the cache; it is rasterised at the size that fills its tile.
                let side = render::start_glyph_px(px);
                let raster = glyph::rasterize(Glyph::Windows, side);
                crate::trace::step("dock icons glyph raster");
                if let Some(img) = raster {
                    match glass.set_image(i, &img.rgba, img.size[0], img.size[1], Alpha::Straight) {
                        Ok(()) => self.has_image[i] = true,
                        Err(e) => log::warn!("dock start glyph: {e}"),
                    }
                    crate::trace::step("dock icons glyph upload");
                }
                continue;
            }
            // A stack's folder and the bin's two states have their own keys (`Shared::special_image`).
            let img = match sh.special_image(item, px) {
                Some(img) => img,
                None => {
                    let Some(target) = &item.target else { continue };
                    sh.icons.borrow_mut().get_for(Asker::Dock, target, px)
                }
            };
            crate::trace::step("dock icons cache get");
            if let Some(img) = img {
                match glass.set_image(i, &img.rgba, img.w, img.h, Alpha::Premultiplied) {
                    Ok(()) => self.has_image[i] = true,
                    Err(e) => log::warn!("dock icon {}: {e}", item.name),
                }
                crate::trace::step("dock icons upload");
            }
        }
    }

    /// The icon worker delivered (the app pumped the cache once for all its users).
    pub(super) fn on_icons(&mut self, sh: &mut Shared, bar: &mut BarWindow) {
        self.ensure_images(sh, bar.glass());
        if !self.animator.is_animating() {
            self.render(bar.glass());
        }
    }
}

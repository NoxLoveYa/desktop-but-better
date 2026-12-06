//! The scene items made from the CPU model, by slot.

use std::collections::BTreeMap;

use dbb_glass::{GlassItem, Gpu, ImageId, ItemId, ItemKind, Quad, RectF, Scene};

use crate::glass_window::content::{Content, PieceData, Slot};
use crate::glass_window::look::{overlay_params, Look, Snapped};
use crate::glass_window::refraction::{piece_params, reserve_of};

/// Where the model is drawn: a window of `window` px, and in refraction the canvas reaches `grow` px beyond it on every side
/// (`None` in option B, where the canvas is the window).
#[derive(Clone, Copy, Debug)]
pub(super) struct Canvas {
    pub(super) window: [u32; 2],
    pub(super) grow: Option<u32>,
}

/// The scene items made from the model, by slot. `sync` is the whole contract between the model and the scene: it
/// leaves the scene untouched (so `prepare` says "nothing to draw") when the model did not change.
#[derive(Default)]
pub(super) struct Items {
    /// Overlay glass per piece (`None`: it did not fit, or is not made yet).
    pub(super) glass: Vec<Option<ItemId>>,
    pub(super) images: BTreeMap<Slot, (ImageId, u64)>,
    pub(super) quads: BTreeMap<Slot, ItemId>,
}

impl Items {
    /// `window`: the size of the window (the layer). `grow`: `None` in option B, where the canvas is the window and the
    /// glass is overlay-only; `Some(g)` in refraction, where the canvas is the window grown by `g` on every side and
    /// everything the model places (glass, quads) moves by `(g, g)` into canvas coordinates.
    pub(super) fn sync(
        &mut self,
        scene: &mut Scene,
        gpu: &Gpu,
        content: &Content,
        look: &Look,
        dpi: u32,
        canvas: Canvas,
    ) {
        self.sync_glass(scene, content, look, dpi, canvas.window, canvas.grow);
        self.sync_images(scene, gpu, content);
        self.sync_quads(scene, content, canvas.grow.map_or(0.0, |g| g as f32));
    }

    /// Removes every glass item: the next `sync` makes them again as the other kind (overlay-only or full glass).
    pub(super) fn reset_glass(&mut self, scene: &mut Scene) {
        for id in self.glass.drain(..).flatten() {
            scene.remove(id);
        }
    }

    fn sync_glass(
        &mut self,
        scene: &mut Scene,
        content: &Content,
        look: &Look,
        dpi: u32,
        window: [u32; 2],
        grow: Option<u32>,
    ) {
        if self.glass.len() < content.pieces.len() {
            self.glass.resize(content.pieces.len(), None);
        }
        let off = grow.map_or(0, |g| g as i32);
        for (i, p) in content.pieces.iter().enumerate() {
            let s = Snapped::of(p.rect);
            // The room to the edge of the canvas: the window's own, plus the growth in refraction.
            let room = s.room(window) + off;
            let size = [s.w as f32, s.h as f32];
            let c = s.centre();
            let centre = [c[0] + off, c[1] + off];
            let (params, reserve) = match grow {
                // A flat panel has no edge for an overlay to draw: the sprite shows alone.
                None if p.flat => (None, None),
                None => (overlay_params(look, size, p.radius, dpi, room), None),
                Some(_) => {
                    // The snapped piece: the glass edges fall on whole pixels, as the overlay's do.
                    let snapped = PieceData {
                        rect: RectF {
                            x: s.left as f32,
                            y: s.top as f32,
                            w: size[0],
                            h: size[1],
                        },
                        ..*p
                    };
                    (
                        piece_params(look, &snapped, dpi, room),
                        reserve_of(look, &snapped, dpi, room),
                    )
                }
            };
            match (params, self.glass[i]) {
                (Some(params), Some(id)) => {
                    scene.set_glass(id, &GlassItem { centre, params });
                    scene.set_reads_backdrop(id, p.reads_backdrop);
                    scene.set_visible(id, true);
                    if let Some(reserve) = reserve {
                        scene.reserve_glass(id, reserve);
                    }
                }
                (Some(params), None) => {
                    let id = scene.insert(i as i32, ItemKind::Glass(GlassItem { centre, params }));
                    scene.set_reads_backdrop(id, p.reads_backdrop);
                    if let Some(reserve) = reserve {
                        scene.reserve_glass(id, reserve);
                    }
                    self.glass[i] = Some(id);
                }
                // Too little room around the piece (or no area): the sprite shows alone.
                (None, Some(id)) => scene.set_visible(id, false),
                (None, None) => {}
            }
        }
        for id in self.glass.drain(content.pieces.len()..).flatten() {
            scene.remove(id);
        }
    }

    fn sync_images(&mut self, scene: &mut Scene, gpu: &Gpu, content: &Content) {
        for (slot, data) in &content.images {
            let [w, h] = data.size;
            match self.images.get(slot).copied() {
                Some((_, version)) if version == data.version => {}
                Some((id, _)) => match scene.replace_image(gpu, id, &data.rgba, w, h, data.alpha) {
                    Ok(()) => {
                        self.images.insert(*slot, (id, data.version));
                    }
                    Err(e) => log::warn!("image {slot:?}: {e}"),
                },
                None => match scene.add_image(gpu, &data.rgba, w, h, data.alpha) {
                    Ok(id) => {
                        self.images.insert(*slot, (id, data.version));
                    }
                    Err(e) => log::warn!("image {slot:?}: {e}"),
                },
            }
        }
    }

    /// Quads, then the removal of the quads and images the model no longer has (quads first: the scene refuses to
    /// free an image a quad still names).
    fn sync_quads(&mut self, scene: &mut Scene, content: &Content, off: f32) {
        for (slot, q) in &content.quads {
            // An image the model dropped is already gone from the quad, whatever the scene still holds.
            let image = q
                .image
                .filter(|s| content.images.contains_key(s))
                .and_then(|s| self.images.get(&s))
                .map(|(id, _)| *id);
            let rect = RectF {
                x: q.rect.x + off,
                y: q.rect.y + off,
                ..q.rect
            };
            let quad = Quad {
                rect,
                corner_radius_px: q.radius,
                fill: q.fill,
                image,
                opacity: q.opacity,
            };
            match self.quads.get(slot) {
                Some(id) => {
                    scene.set_quad(*id, &quad);
                    scene.set_z(*id, q.z);
                }
                None => {
                    let id = scene.insert(q.z, ItemKind::Quad(quad));
                    self.quads.insert(*slot, id);
                }
            }
        }
        self.quads.retain(|slot, id| {
            let keep = content.quads.contains_key(slot);
            if !keep {
                scene.remove(*id);
            }
            keep
        });
        self.images.retain(|slot, (id, _)| {
            let keep = content.images.contains_key(slot);
            if !keep {
                if let Err(e) = scene.remove_image(*id) {
                    log::warn!("image {slot:?}: {e}");
                }
            }
            keep
        });
    }
}

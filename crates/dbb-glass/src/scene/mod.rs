//! The z-ordered scene: glass, content quads and custom-painted items drawn in one frame (the
//! design is in `docs/glass-layers.md`).
//!
//! A [`Scene`] holds items with an integer `z`; drawing goes in ascending `(z, seq)`, where
//! `seq` is the insertion order, so equal `z` draws in the order the items were inserted.
//!
//! * **Glass refracts everything below it, content above it stays sharp.** A glass item
//!   (see [`GlassItem`]) blurs and bends the backdrop and every item with a lower `z` under
//!   its footprint; items with a higher `z` are drawn on top of it, unblurred. A button glass
//!   over a dock panel therefore refracts the panel and the icons below it.
//! * [`Quad`]: a rounded rect with a solid or gradient fill and an optional image. Its
//!   uniform holds canvas coordinates only, so one binding serves every destination.
//! * Images are shared by [`ImageId`]: many quads, one texture. [`Scene::add_image`] uploads
//!   an image; [`Scene::replace_image`] swaps the pixels (a size or DPI change re-rasterises,
//!   never per frame); [`Scene::remove_image`] frees it. Pixels are premultiplied on upload
//!   when given as [`Alpha::Straight`].
//! * [`CustomPaint`]: the hook for text or egui, painted into a pass the scene prepared.
//!
//! # Outputs
//!
//! [`SceneOutput::Composite`] draws onto a canvas-sized texture that already holds the
//! backdrop. [`SceneOutput::Layer`] draws a transparent, premultiplied layer, the content of a
//! DirectComposition swap chain, whose top-left pixel sits at a canvas position. Both give the
//! same pixels: a layer composited over the backdrop on the CPU equals the Composite result.
//!
//! # A frame
//!
//! The scene is **event-driven**: nothing is recorded unless something changed. Setters only
//! mark state dirty. [`Scene::prepare`] brings the GPU state up to date (allocating only what
//! changed) and returns `false` when there is nothing to draw, so an idle application skips
//! the frame; on `true`, [`Scene::encode_composite`] or [`Scene::encode_layer`] records the
//! planned passes and allocates nothing.
//!
//! ```no_run
//! use dbb_glass::{wgpu, Gpu, GlassItem, ItemKind, Scene, SceneError};
//!
//! /// Call on every event that may change pixels (input, a new backdrop frame, a timer tick),
//! /// after the setters. `view` is a view of the layer's swap chain texture.
//! fn frame(
//!     gpu: &Gpu,
//!     scene: &mut Scene,
//!     view: &wgpu::TextureView,
//! ) -> Result<bool, SceneError> {
//!     if !scene.prepare(gpu)? {
//!         return Ok(false); // nothing changed: no frame, no GPU work
//!     }
//!     let mut encoder = gpu.device.create_command_encoder(&Default::default());
//!     scene.encode_layer(&mut encoder, view, None);
//!     gpu.queue.submit([encoder.finish()]);
//!     Ok(true)
//! }
//! ```
//!
//! # Planning
//!
//! The pure planner in [`plan`] decides which glass reads the backdrop `B` (nothing below it
//! in its footprint: the cheap path) and which reads the composite so far: the Composite
//! target `T`, or in Layer mode a shared work texture `W`. A glass with something drawn below
//! it is *dependent* ([`PrepareStats::dependent_glass`] counts them): its blur reads the
//! composite so far, which costs extra passes and a hand-over between them. This module owns the GPU side: pipelines, blur chains, snapshots,
//! `W`, per-destination uniforms and the images.
//!
//! A scene with one glass item runs exactly the passes, uniforms and pixels of
//! [`GlassRenderer`](crate::renderer::GlassRenderer) in both modes.
//!
//! # Files
//!
//! * `types`: the public types (pipelines, output, items, errors, statistics).
//! * `custom`: [`CustomPaint`] and [`PaintView`].
//! * `item`: private per-item GPU state and the pure helpers that compare items.
//! * `prepare`: `Scene::prepare` and everything it allocates or writes.
//! * `encode`: `encode_composite`, `encode_layer` and the draw helpers.

mod custom;
mod encode;
mod glass;
mod item;
pub mod plan;
mod prepare;
mod types;

use std::{
    cell::OnceCell,
    sync::atomic::{AtomicU32, Ordering},
};

use crate::{
    content::{Alpha, ContentImage, ViewBinding},
    gpu::Gpu,
};

use self::{
    encode::{composite_view_of, output_view, pass_labels},
    item::{
        find_item, in_order, quad_change_replans, quad_draws, same_glass, same_quad, Dirty,
        GlassSetup, ImageEntry, Item, ItemGpu, OrderKey, Work,
    },
    plan::Plan,
};

pub use self::custom::{CustomPaint, PaintView};
pub use self::plan::ItemId;
pub use self::types::{
    GlassItem, ImageId, ItemKind, LayerPipelines, PassLabel, PrepareStats, Quad, SceneError,
    SceneOutput,
};

/// Hands out a distinct tag to every scene, so an [`ImageId`] is only valid in the scene that
/// made it.
static NEXT_SCENE: AtomicU32 = AtomicU32::new(0);

/// The items of one canvas and the GPU state to draw them. See the [module](self) docs for the
/// model and the frame loop.
///
/// The scene does not own the backdrop: it samples the texture it was given and expects the
/// caller to keep that texture's pixels current ([`backdrop_changed`](Self::backdrop_changed)).
pub struct Scene {
    pipelines: LayerPipelines,
    backdrop: wgpu::Texture,
    output: SceneOutput,
    /// Composite mode: view of the registered target.
    composite_view: Option<wgpu::TextureView>,
    canvas: [u32; 2],
    items: Vec<Item>,
    images: Vec<ImageEntry>,
    /// Stamped into every `ImageId` this scene makes (`NEXT_SCENE`).
    scene_tag: u32,
    next_id: u32,
    next_seq: u64,
    next_image: u32,
    /// Counter that stamps image versions.
    image_stamp: u64,
    dirty: Dirty,
    /// Bumped when `B`, `T` or `W` is a different texture, so blur chains and snapshots are
    /// rebuilt.
    epoch: u64,
    /// Bumped when the uniforms of every item change (canvas size, destination origins).
    uniform_gen: u64,
    plan: Plan,
    /// Order key of the last glass item of `plan` (`last_glass_key`); valid while no re-plan
    /// is pending.
    glass_top: Option<OrderKey>,
    /// The labels of `plan`, built when asked for (`Scene::passes`); reset by a re-plan.
    passes: OnceCell<Vec<PassLabel>>,
    stats: PrepareStats,
    /// Group-0 view of the output (`T` or `L`).
    target: ViewBinding,
    work: Option<Work>,
}

impl Scene {
    /// A scene over `backdrop` (the canvas: any 8-bit format, sampled by the shaders).
    /// Nothing is drawn until `prepare` and an `encode_*` call.
    pub fn new(
        gpu: &Gpu,
        pipelines: &LayerPipelines,
        backdrop: &wgpu::Texture,
        output: SceneOutput,
    ) -> Self {
        let target = ViewBinding::new(&pipelines.content, &gpu.device, output_view(&output));
        Self {
            pipelines: pipelines.clone(),
            canvas: [backdrop.width(), backdrop.height()],
            backdrop: backdrop.clone(),
            composite_view: composite_view_of(&output),
            output,
            items: Vec::new(),
            images: Vec::new(),
            scene_tag: NEXT_SCENE.fetch_add(1, Ordering::Relaxed),
            next_id: 0,
            next_seq: 0,
            next_image: 0,
            image_stamp: 0,
            dirty: Dirty {
                plan: true,
                frame: true,
            },
            epoch: 0,
            uniform_gen: 0,
            plan: Plan {
                glass: Vec::new(),
                work_region: None,
                steps: Vec::new(),
            },
            glass_top: None,
            passes: OnceCell::new(),
            stats: PrepareStats::default(),
            target,
            work: None,
        }
    }

    // ---- scene-level changes ----

    /// Changes where the scene draws. A different Composite texture, or a switch between
    /// modes, rebuilds the blur chains that read the composite; a Layer that only moves,
    /// resizes or changes its clear colour rebuilds nothing.
    pub fn set_output(&mut self, output: SceneOutput) {
        if output == self.output {
            return;
        }
        let textures_change = match (&self.output, &output) {
            (SceneOutput::Composite { target: a }, SceneOutput::Composite { target: b }) => a != b,
            (SceneOutput::Layer { .. }, SceneOutput::Layer { .. }) => false,
            _ => true,
        };
        if textures_change {
            self.epoch += 1;
        }
        self.composite_view = composite_view_of(&output);
        self.output = output;
        self.uniform_gen += 1;
        self.dirty.plan = true;
        self.dirty.frame = true;
    }

    /// A new backdrop texture (a resize or a new capture texture). Use `backdrop_changed`
    /// when the pixels of the same texture changed.
    pub fn set_backdrop(&mut self, backdrop: &wgpu::Texture) {
        if *backdrop == self.backdrop {
            return;
        }
        self.backdrop = backdrop.clone();
        self.canvas = [backdrop.width(), backdrop.height()];
        self.epoch += 1;
        self.uniform_gen += 1;
        self.dirty.plan = true;
        self.dirty.frame = true;
    }

    /// The pixels of the same backdrop texture changed. The next `encode` reads them; the
    /// next `prepare` returns `true` and does nothing else.
    pub fn backdrop_changed(&mut self) {
        self.dirty.frame = true;
    }

    // ---- items ----

    /// Adds an item at stacking value `z` (higher draws later, on top) and returns its id.
    /// Items with equal `z` draw in insertion order. The id is never reused in this scene.
    pub fn insert(&mut self, z: i32, kind: ItemKind) -> ItemId {
        let id = ItemId(self.next_id);
        self.next_id += 1;
        let seq = self.next_seq;
        self.next_seq += 1;
        self.items.push(Item {
            id,
            z,
            seq,
            visible: true,
            kind,
            gpu: ItemGpu::None,
            uniforms_dirty: true,
            reserve: [0, 0],
            reads_backdrop: false,
        });
        self.dirty.plan = true;
        self.dirty.frame = true;
        id
    }

    /// Removes an item and frees its GPU state. An unknown id does nothing.
    pub fn remove(&mut self, id: ItemId) {
        if let Some(index) = find_item(&self.items, id) {
            self.items.remove(index);
            self.dirty.plan = true;
            self.dirty.frame = true;
        }
    }

    /// Changes the stacking value. `seq` is kept, so equal `z` still draws in insertion
    /// order. An unknown id does nothing.
    pub fn set_z(&mut self, id: ItemId, z: i32) {
        if let Some(item) = self.item_mut(id) {
            if item.z != z {
                item.z = z;
                self.dirty.plan = true;
                self.dirty.frame = true;
            }
        }
    }

    /// An invisible item draws nothing and causes no dependency. Its GPU state is kept.
    pub fn set_visible(&mut self, id: ItemId, visible: bool) {
        if let Some(item) = self.item_mut(id) {
            if item.visible != visible {
                item.visible = visible;
                self.dirty.plan = true;
                self.dirty.frame = true;
            }
        }
    }

    /// Replaces a glass item. Equal values do nothing; look values only cost one uniform
    /// write per destination; a move, a resize or a blur change re-plans. A move or a resize
    /// of a blurred glass moves the existing blur chain
    /// ([`BlurChain::set_region`](crate::blur::BlurChain::set_region)) and allocates nothing
    /// while the new draw rect fits the reserve ([`reserve_glass`](Self::reserve_glass));
    /// changing the blur (sigma, decimation, source) rebuilds the chain. An unknown id or a
    /// non-glass item does nothing.
    ///
    /// **Animated glass must pin its blur.** The resolved sigma follows the glass size
    /// (`GlassParams::resolve`: a fraction of the shorter side), so a glass that grows or
    /// shrinks changes sigma, and with it the chain, on every frame. Pin the blur for the
    /// whole animation (`GlassParams::with_blur`, or `blur_scale` and `blur_decimation`, taken
    /// from the glass at rest or at its largest size) and reserve the largest size
    /// ([`reserve_glass`](Self::reserve_glass)).
    pub fn set_glass(&mut self, id: ItemId, glass: &GlassItem) {
        let canvas = self.canvas;
        let Some(item) = self.item_mut(id) else {
            return;
        };
        let ItemKind::Glass(old) = &mut item.kind else {
            return;
        };
        if same_glass(old, glass) {
            return;
        }
        let geometry_changed = GlassSetup::new(old, canvas) != GlassSetup::new(glass, canvas);
        old.clone_from(glass);
        // The uniforms are written at the next `prepare` that has the item in the draw order.
        item.uniforms_dirty = true;
        // A hidden item is not in the draw order: nothing to re-plan or redraw until it is
        // shown again (`set_visible` re-plans).
        if item.visible {
            if geometry_changed {
                self.dirty.plan = true;
            }
            self.dirty.frame = true;
        }
    }

    /// Reserves blur textures for a glass item whose draw rect (size plus margin) will grow
    /// up to `size` (width, height in px): a resize through [`set_glass`](Self::set_glass)
    /// within it, like a move, rewrites uniforms only and allocates nothing. Without a
    /// reserve the textures fit the draw rect of the first `prepare`, and the first growth
    /// beyond them allocates once and keeps the larger size (the reserve never shrinks).
    /// Applied at the next `prepare`; a larger reserve than the textures hold allocates then.
    /// The reserve is clamped to the canvas. An unknown id or a non-glass item does nothing.
    ///
    /// A reserve only helps while the blur stays the same: pin sigma and decimation for the
    /// animation (see [`set_glass`](Self::set_glass)), or every frame rebuilds the chain.
    pub fn reserve_glass(&mut self, id: ItemId, size: [u32; 2]) {
        let Some(item) = self.item_mut(id) else {
            return;
        };
        if !matches!(item.kind, ItemKind::Glass(_)) || item.reserve == size {
            return;
        }
        item.reserve = size;
        if item.visible {
            self.dirty.plan = true;
            self.dirty.frame = true;
        }
    }

    /// A glass that reads the plain backdrop, whatever is drawn below it (default off): it is
    /// never dependent, so it costs no work texture, snapshot or composite blur. It is still
    /// drawn at its `z`, over what lies below; only its blur and refraction see the backdrop
    /// and not those items. For a glass whose look does not need the items below it, such as
    /// a plate on a translucent strip. An unknown id or a non-glass item does nothing.
    pub fn set_reads_backdrop(&mut self, id: ItemId, reads: bool) {
        let Some(item) = self.item_mut(id) else {
            return;
        };
        if !matches!(item.kind, ItemKind::Glass(_)) || item.reads_backdrop == reads {
            return;
        }
        item.reads_backdrop = reads;
        if item.visible {
            self.dirty.plan = true;
            self.dirty.frame = true;
        }
    }

    /// Replaces a quad. Equal values do nothing; a look change (fill, radius, image,
    /// opacity above 0 to opacity above 0) costs one uniform write, and a new bind group when
    /// the image changed; opacity to or from 0 re-plans, and so does a move or a resize,
    /// except of a quad drawn after every glass item (higher `z`, or equal `z` and inserted
    /// later): nothing below a glass changes, so it costs the one uniform write too, wherever
    /// it goes, over a glass or away from it. A quad that is not in the draw order before or
    /// after (hidden, opacity 0, no area) asks for no frame. An unknown id or a non-quad item
    /// does nothing.
    pub fn set_quad(&mut self, id: ItemId, quad: &Quad) {
        // Valid whenever no re-plan is pending; with one pending the flag is set already.
        let glass_top = self.glass_top;
        let Some(item) = self.item_mut(id) else {
            return;
        };
        let ItemKind::Quad(old) = &mut item.kind else {
            return;
        };
        if same_quad(old, quad) {
            return;
        }
        let replan = quad_change_replans(old, quad, (item.z, item.seq), glass_top);
        let drawn_before = item.visible && quad_draws(old);
        old.clone_from(quad);
        item.uniforms_dirty = true;
        if drawn_before || (item.visible && quad_draws(quad)) {
            if replan {
                self.dirty.plan = true;
            }
            self.dirty.frame = true;
        }
    }

    /// A custom item changed (its look, or its bounds): the next `prepare` returns `true`
    /// and calls its `prepare`. New bounds re-plan. An unknown id or a non-custom item does
    /// nothing.
    pub fn invalidate(&mut self, id: ItemId) {
        let Some(item) = self.item(id) else {
            return;
        };
        let ItemKind::Custom(custom) = &item.kind else {
            return;
        };
        if !item.visible {
            return;
        }
        let replan = match &item.gpu {
            ItemGpu::Custom(planned) => planned.bounds != custom.bounds(),
            _ => true,
        };
        if replan {
            self.dirty.plan = true;
        }
        self.dirty.frame = true;
    }

    // ---- images ----

    /// Uploads an RGBA8 image (`w * h * 4` bytes), premultiplying it on the CPU when `alpha`
    /// is `Straight`, and returns its id. Quads reference it by id, so many quads share one
    /// texture. There are no mipmaps: supply icons at about the drawn size.
    pub fn add_image(
        &mut self,
        gpu: &Gpu,
        rgba: &[u8],
        w: u32,
        h: u32,
        alpha: Alpha,
    ) -> Result<ImageId, SceneError> {
        let image = ContentImage::new(&gpu.device, &gpu.queue, "scene image", rgba, w, h, alpha)
            .map_err(SceneError::BadImage)?;
        let id = ImageId {
            scene: self.scene_tag,
            index: self.next_image,
        };
        self.next_image += 1;
        self.image_stamp += 1;
        self.images.push(ImageEntry {
            id,
            version: self.image_stamp,
            image,
        });
        Ok(id)
    }

    /// Replaces the pixels (and the size) of an image: the way to re-rasterise a label, an
    /// icon or an SVG after a size or DPI change. Every quad that uses it gets a new bind
    /// group and one uniform write at the next `prepare`; nothing is re-planned. On an error
    /// the old image stays.
    pub fn replace_image(
        &mut self,
        gpu: &Gpu,
        id: ImageId,
        rgba: &[u8],
        w: u32,
        h: u32,
        alpha: Alpha,
    ) -> Result<(), SceneError> {
        if self.image(id).is_none() {
            return Err(SceneError::UnknownImage { id });
        }
        let image = ContentImage::new(&gpu.device, &gpu.queue, "scene image", rgba, w, h, alpha)
            .map_err(SceneError::BadImage)?;
        self.image_stamp += 1;
        let stamp = self.image_stamp;
        if let Some(entry) = self.images.iter_mut().find(|entry| entry.id == id) {
            entry.image = image;
            entry.version = stamp;
        }
        let mut visible_use = false;
        for item in &mut self.items {
            if matches!(&item.kind, ItemKind::Quad(quad) if quad.image == Some(id)) {
                item.uniforms_dirty = true;
                visible_use |= in_order(item);
            }
        }
        if visible_use {
            self.dirty.frame = true;
        }
        Ok(())
    }

    /// Frees an image. A quad that still references it (visible or not) is an error.
    pub fn remove_image(&mut self, id: ImageId) -> Result<(), SceneError> {
        let Some(index) = self.images.iter().position(|entry| entry.id == id) else {
            return Err(SceneError::UnknownImage { id });
        };
        let used = self
            .items
            .iter()
            .any(|item| matches!(&item.kind, ItemKind::Quad(quad) if quad.image == Some(id)));
        if used {
            return Err(SceneError::ImageInUse { id });
        }
        self.images.remove(index);
        Ok(())
    }

    fn image(&self, id: ImageId) -> Option<&ImageEntry> {
        self.images.iter().find(|entry| entry.id == id)
    }

    fn item(&self, id: ItemId) -> Option<&Item> {
        find_item(&self.items, id).map(|index| &self.items[index])
    }

    fn item_mut(&mut self, id: ItemId) -> Option<&mut Item> {
        find_item(&self.items, id).map(|index| &mut self.items[index])
    }

    // ---- read-outs ----

    /// One label per timed render pass, in encode order (`"blur H #0"`, `"blur V #0"`,
    /// `"work"`, `"target"`). Copies are not timed. Valid after `prepare`. The labels are
    /// built on the first call after a re-plan, never by `prepare`.
    pub fn passes(&self) -> &[PassLabel] {
        self.passes.get_or_init(|| pass_labels(&self.plan))
    }

    /// What the last [`prepare`](Self::prepare) did and facts about the current plan.
    pub fn stats(&self) -> PrepareStats {
        self.stats
    }
}

//! The z-ordered scene of the glass layer renderer (see `docs/glass-layers.md`).
//!
//! A [`Scene`] holds items with an integer `z`; drawing goes in ascending `(z, seq)`. Items
//! are glass, content quads and custom-painted items. A glass item refracts and blurs
//! everything below it (the backdrop and every item with a lower `z`); items above it are
//! drawn sharp. The pure planner in `plan.rs` decides which glass reads the backdrop `B`
//! (nothing below it in its footprint: today's path) and which reads the composite so far,
//! `K`: the Composite target `T`, or in Layer mode a shared work texture `W`. This module
//! owns the GPU side: pipelines, blur chains, snapshots, `W`, per-destination uniforms,
//! images, `prepare` (event-driven, allocates only what changed) and `encode_composite` /
//! `encode_layer` (record the planned passes, allocate nothing).
//!
//! A scene with one glass item runs exactly the passes, uniforms and pixels of
//! [`GlassRenderer`](crate::glass::GlassRenderer) in both modes.
//!
//! * [`Quad`]: a rounded rect with a solid or gradient fill and an optional image. Its
//!   uniform holds canvas coordinates only, so one binding serves every destination.
//! * Images are shared by [`ImageId`]: many quads, one texture. [`Scene::add_image`] uploads a
//!   premultiplied `ContentImage`; [`Scene::replace_image`] swaps the pixels (a size or DPI
//!   change re-rasterises, never per frame); [`Scene::remove_image`] frees it.
//! * [`CustomPaint`]: the hook for text or egui, painted into a pass the scene prepared.

use std::sync::atomic::{AtomicU32, Ordering};

use crate::{
    blur::{BlurChain, BlurPipeline},
    content::{
        BlitBinding, BlitPipeline, ContentImage, ContentPipeline, QuadBinding, QuadParams, View,
        ViewBinding,
    },
    glass::{GlassPipeline, OutputMode},
    gpu::{timestamp_writes, Gpu, Rect, FORMAT},
    params::{GlassParams, GLASS_UNIFORM_BYTES},
    plan::{self, GlassGeom, GlassPlan, Plan, PlanItem, PlanMode, Source, Step},
};

pub use crate::content::{Alpha, Fill, ImageError};
pub use crate::plan::{ItemId, RectF};

/// Label of one timed render pass, in encode order (see [`Scene::passes`]).
pub type PassLabel = String;

/// Hands out a distinct tag to every scene, so an [`ImageId`] is only valid in the scene that
/// made it.
static NEXT_SCENE: AtomicU32 = AtomicU32::new(0);

// ---------------------------------------------------------------------------------------
// Public types
// ---------------------------------------------------------------------------------------

/// Every pipeline a scene needs, built once per device and shared by any number of scenes.
#[derive(Clone)]
pub struct LayerPipelines {
    /// Glass with premultiplied src-over blending (Composite target, `W`, blended Layer).
    glass_blend: GlassPipeline,
    /// Glass written as-is (Layer target cleared to transparent, nothing underneath).
    glass_write: GlassPipeline,
    blur: BlurPipeline,
    content: ContentPipeline,
    blit: BlitPipeline,
}

impl LayerPipelines {
    /// The queue is only used once, to fill the shared 1x1 white texture of the content
    /// pipeline.
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        let content = ContentPipeline::new(device, queue);
        let blit = BlitPipeline::new(device, &content);
        Self {
            glass_blend: GlassPipeline::new(device, OutputMode::Composite),
            glass_write: GlassPipeline::new(device, OutputMode::Layer),
            blur: BlurPipeline::new(device),
            content,
            blit,
        }
    }
}

/// Where a frame is drawn.
#[derive(Clone, PartialEq, Debug)]
pub enum SceneOutput {
    /// Draw onto a canvas-sized `FORMAT` texture that holds the backdrop on entry. The
    /// texture needs `RENDER_ATTACHMENT | TEXTURE_BINDING | COPY_SRC` (`Gpu::target` has all
    /// three).
    Composite { target: wgpu::Texture },
    /// Draw a layer whose top-left pixel sits at canvas pixel `origin`, cleared to `clear`
    /// first. Transparent black allows the no-blend glass write. The target view is given
    /// to [`Scene::encode_layer`].
    Layer {
        origin: [i32; 2],
        size: [u32; 2],
        clear: wgpu::Color,
    },
}

/// A glass item: the glass look placed by an integer centre (canvas pixels), as
/// `GlassRenderer` does. Its draw rect (`GlassParams::draw_rect`) must lie fully inside the
/// canvas. Give glass items distinct `z` values: with equal `z` the one inserted first is
/// "below".
#[derive(Clone, Debug)]
pub struct GlassItem {
    pub centre: [i32; 2],
    pub params: GlassParams,
}

/// Identifies an image added with [`Scene::add_image`]. Never reused within a scene, and only
/// valid in that scene: another scene does not know it (`SceneError::UnknownImage`).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct ImageId {
    /// The scene that made it (`Scene::scene_tag`).
    scene: u32,
    index: u32,
}

/// The one content kind: a rounded rect, filled, optionally textured.
/// Pixel = image texel (white when `image` is `None`) * fill * coverage * opacity.
///
/// The rect is in canvas pixels, anti-aliased at its edges; the image is stretched over it
/// (one texel per pixel when the rect is integer-aligned and as big as the image). An item
/// with opacity 0, or a rect without area, draws nothing and causes no dependency.
#[derive(Clone, PartialEq, Debug)]
pub struct Quad {
    pub rect: RectF,
    /// Also clips the image (rounded icons); the shader clamps it to half the shorter side.
    pub corner_radius_px: f32,
    /// `Fill::Solid([1.0; 4])` for an untinted image.
    pub fill: Fill,
    pub image: Option<ImageId>,
    pub opacity: f32,
}

/// One destination a custom item is painted into this frame (see [`CustomPaint::prepare`]).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct PaintView {
    /// Canvas pixel of the destination texture's top-left texel.
    pub origin: [i32; 2],
    pub size: [u32; 2],
    /// Canvas pixels the item may touch in this destination: its bounds clipped to the
    /// destination (and to the work region in `W`). Empty (`w == 0`) when nothing is left;
    /// the scene then does not call `paint` for this view.
    pub scissor: Rect,
}

/// Hook for content the scene does not know: text, egui. The scene plans with `bounds`,
/// calls `prepare` when it draws, and `paint` inside the pass of each destination.
pub trait CustomPaint: Send {
    /// Canvas-pixel bounds, conservative: used for the dependency check and the scissor.
    /// When they change, call [`Scene::invalidate`]; the scene paints with the bounds it
    /// planned with.
    fn bounds(&self) -> Rect;

    /// Called by [`Scene::prepare`] whenever it returns `true` while the item is in the
    /// draw order, after the plan is up to date. `views[0]` is the output target, `views[1]`
    /// (only when the item is also drawn into the work texture `W`, Layer mode below a
    /// dependent glass) is `W`. Upload buffers here; return `true` when anything was
    /// uploaded (counted in `PrepareStats::custom_updated`).
    fn prepare(&mut self, gpu: &Gpu, views: &[PaintView]) -> bool;

    /// Records draws into `pass` for `views[view_index]`: premultiplied colour, src-over
    /// blend, target format `FORMAT`. The viewport covers the whole destination and the
    /// scissor is already set; do not widen it. Set your own pipeline and bind groups: the
    /// pass state left by other items is unspecified.
    fn paint(&self, pass: &mut wgpu::RenderPass<'_>, view_index: usize);
}

/// What an item is. Extensible: new kinds are added as variants.
#[non_exhaustive]
pub enum ItemKind {
    Glass(GlassItem),
    Quad(Quad),
    /// Extension hook (text, egui).
    Custom(Box<dyn CustomPaint>),
}

impl std::fmt::Debug for ItemKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Glass(glass) => f.debug_tuple("Glass").field(glass).finish(),
            Self::Quad(quad) => f.debug_tuple("Quad").field(quad).finish(),
            Self::Custom(_) => f.write_str("Custom(..)"),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SceneError {
    /// A visible glass item's draw rect is not fully inside the canvas.
    GlassOutsideCanvas { id: ItemId },
    /// A visible glass item has an empty draw rect (size and margin round to 0).
    GlassEmpty { id: ItemId },
    /// The Composite target is not a canvas-sized `FORMAT` texture with the needed usages.
    BadCompositeTarget(&'static str),
    /// No image of this scene has this id (removed, or made by another scene). `prepare`
    /// returns it for a drawn quad that references one, whether the quad is new or only
    /// changed its look.
    UnknownImage { id: ImageId },
    /// `remove_image`: a quad still references the image.
    ImageInUse { id: ImageId },
    /// An image upload was refused (no pixels, or a buffer of the wrong length).
    BadImage(ImageError),
}

impl std::fmt::Display for SceneError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::GlassOutsideCanvas { id } => {
                write!(f, "glass item {} lies outside the canvas", id.0)
            }
            Self::GlassEmpty { id } => write!(f, "glass item {} has an empty draw rect", id.0),
            Self::BadCompositeTarget(why) => write!(f, "bad composite target: {why}"),
            Self::UnknownImage { id } => write!(f, "image {} does not exist", id.index),
            Self::ImageInUse { id } => write!(f, "image {} is still used by a quad", id.index),
            Self::BadImage(why) => write!(f, "bad image: {why}"),
        }
    }
}

impl std::error::Error for SceneError {}

/// What the last `prepare` did, plus facts about the current plan. Counters are reset by
/// every `prepare` call, including one that returns `false`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PrepareStats {
    /// The scene was re-planned (sort, dependencies, work region, GPU state).
    pub replanned: bool,
    /// Uniform buffer writes (`write_buffer` calls).
    pub buffers_written: u32,
    /// Textures created (a blur chain counts two, three when it decimates; `W` and a snapshot
    /// one each).
    pub textures_created: u32,
    /// The work texture `W` was (re)allocated.
    pub work_allocated: bool,
    /// Custom items whose `prepare` returned `true`.
    pub custom_updated: u32,
    /// Timed render passes of the current plan, one per label of `Scene::passes` (blur passes
    /// included; the downsample pass of a decimating blur chain is timed with its horizontal
    /// pass, see `blur`).
    pub passes: u32,
    /// Glass items that read the composite so far instead of the backdrop.
    pub dependent_glass: u32,
    /// Layer mode: `D`, the rect of `W` that is drawn.
    pub work_region: Option<Rect>,
}

// ---------------------------------------------------------------------------------------
// Scene state
// ---------------------------------------------------------------------------------------

#[derive(Default)]
struct Dirty {
    plan: bool,
    frame: bool,
}

/// Uniform buffer and bind group of one glass item for one destination.
struct DestBinding {
    uniforms: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
}

/// What invalidates the textures of a glass item (see `Scene::build_glass`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct GlassKey {
    /// `Scene::epoch` when it was built: the source textures `B`, `T`, `W` are the same.
    epoch: u64,
    rect: Rect,
    sigma_bits: u32,
    /// Blur decimation: 1, 2 or 4.
    decimation: u32,
    source: Source,
    /// Footprint of the snapshot texture (unblurred dependent glass only).
    snapshot: Option<Rect>,
}

struct GlassGpu {
    key: GlassKey,
    blur: Option<BlurChain>,
    snapshot: Option<wgpu::Texture>,
    /// What the glass samples: blur output, snapshot, or the backdrop.
    source: wgpu::TextureView,
    /// Region of the canvas that `source` covers (the glass shader's `blur_region`).
    blur_region: Rect,
    target: DestBinding,
    /// Only when `W` and the target have different origins; otherwise `target` serves both.
    work: Option<DestBinding>,
    /// `Scene::uniform_gen` at the last uniform write.
    written_gen: u64,
}

/// GPU state of a quad. The uniform holds canvas coordinates only, so one binding serves
/// every destination.
struct QuadGpu {
    binding: QuadBinding,
    /// The image the bind group holds, with the version of its pixels.
    image: Option<(ImageId, u64)>,
}

/// What the scene planned a custom item with.
struct CustomGpu {
    bounds: Rect,
}

enum ItemGpu {
    None,
    Glass(Box<GlassGpu>),
    Quad(Box<QuadGpu>),
    Custom(CustomGpu),
}

/// An uploaded image. `version` changes whenever the pixels are replaced.
struct ImageEntry {
    id: ImageId,
    version: u64,
    image: ContentImage,
}

struct Item {
    id: ItemId,
    z: i32,
    seq: u64,
    visible: bool,
    kind: ItemKind,
    gpu: ItemGpu,
    /// Look values changed: the next `prepare` rewrites the uniforms.
    uniforms_dirty: bool,
}

/// The work texture `W` (Layer mode): canvas-sized, holds the backdrop and the items below
/// the dependent glass over the work region.
struct Work {
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    binding: ViewBinding,
    blit: BlitBinding,
    /// `Scene::epoch` the blit binding (it reads the backdrop) was built for.
    blit_epoch: u64,
}

/// Which destination a pass draws into.
#[derive(Clone, Copy)]
enum Dest {
    /// `W`, clipped to the work region.
    Work(Rect),
    /// `T` or `L`.
    Target,
}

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
    passes: Vec<PassLabel>,
    stats: PrepareStats,
    /// Group-0 view of the output (`T` or `L`).
    target: ViewBinding,
    work: Option<Work>,
}

fn output_view(output: &SceneOutput) -> View {
    match output {
        SceneOutput::Composite { target } => View {
            origin: [0, 0],
            size: [target.width(), target.height()],
        },
        SceneOutput::Layer { origin, size, .. } => View {
            origin: *origin,
            size: *size,
        },
    }
}

fn composite_view_of(output: &SceneOutput) -> Option<wgpu::TextureView> {
    match output {
        SceneOutput::Composite { target } => {
            Some(target.create_view(&wgpu::TextureViewDescriptor::default()))
        }
        SceneOutput::Layer { .. } => None,
    }
}

// ---- GlassParams access ----
//
// Every read of `GlassParams` in this module is in this block (`GlassItem::draw_rect`,
// `GlassSetup`, `same_glass`) and in `write_glass_uniforms` (`GlassParams::pack`), so a change
// to the fields touches only those.

impl GlassItem {
    pub fn draw_rect(&self) -> Rect {
        self.params.draw_rect(self.centre)
    }
}

/// What the scene reads from a glass item to plan and to build its blur chain: the draw
/// rect, the footprint, and the resolved blur settings.
#[derive(Clone, Copy, PartialEq, Debug)]
struct GlassSetup {
    rect: Rect,
    footprint: Rect,
    /// Blur sigma in pixels; 0 when the glass does not blur.
    sigma: f32,
    /// Blur decimation: 1, 2 or 4.
    decimation: u32,
}

impl GlassSetup {
    fn new(glass: &GlassItem, canvas: [u32; 2]) -> Self {
        let rect = glass.draw_rect();
        let resolved = glass.params.resolve();
        Self {
            rect,
            footprint: plan::footprint(rect, &glass.params, canvas),
            sigma: resolved.chain_sigma_px(),
            decimation: resolved.decimation,
        }
    }

    fn blurred(&self) -> bool {
        self.sigma > 0.0
    }
}

/// True when both glass items would be drawn alike: the centre, every field that reaches
/// the uniforms (the packed bits, which `GlassParams` has no `PartialEq` for) and the ones
/// that only shape the blur chain.
fn same_glass(a: &GlassItem, b: &GlassItem) -> bool {
    let probe = Rect {
        x: 0,
        y: 0,
        w: 0,
        h: 0,
    };
    let pack = |p: &GlassParams| p.pack(probe, [0.0; 2], [0, 0], probe);
    let (ra, rb) = (a.params.resolve(), b.params.resolve());
    a.centre == b.centre
        && ra.margin == rb.margin
        && ra.chain_sigma_px().to_bits() == rb.chain_sigma_px().to_bits()
        && ra.decimation == rb.decimation
        && pack(&a.params)
            .iter()
            .zip(pack(&b.params))
            .all(|(x, y)| x.to_bits() == y.to_bits())
}

// ---- quads ----

fn quad_params(quad: &Quad) -> QuadParams {
    QuadParams {
        rect: [quad.rect.x, quad.rect.y, quad.rect.w, quad.rect.h],
        corner_radius_px: quad.corner_radius_px,
        fill: quad.fill,
        opacity: quad.opacity,
    }
}

fn quad_pixel_bounds(quad: &Quad) -> Rect {
    quad_params(quad).bounds()
}

/// True when both quads draw alike: the same image and the same packed uniform bits (so a
/// NaN does not read as a change every frame).
fn same_quad(a: &Quad, b: &Quad) -> bool {
    let bits = |q: &Quad| quad_params(q).pack(false).map(f32::to_bits);
    a.image == b.image && bits(a) == bits(b)
}

/// A quad draws something: opacity above 0 and a rect with area.
fn quad_draws(quad: &Quad) -> bool {
    quad.opacity > 0.0 && !plan::is_empty(quad_pixel_bounds(quad))
}

// ---- the draw order ----

/// The item is in the `(z, seq)` order: visible, and for content it can touch a pixel (a
/// quad needs opacity above 0 and an area, a custom item non-empty bounds). Items outside
/// it draw nothing and cause no dependency. A glass item with an empty draw rect stays in,
/// so `prepare` can report it.
fn in_order(item: &Item) -> bool {
    item.visible
        && match &item.kind {
            ItemKind::Glass(_) => true,
            ItemKind::Quad(quad) => quad_draws(quad),
            ItemKind::Custom(custom) => !plan::is_empty(custom.bounds()),
        }
}

/// `None` when the item is not in the draw order.
fn plan_item(item: &Item, canvas: [u32; 2]) -> Option<PlanItem> {
    if !in_order(item) {
        return None;
    }
    let (bounds, glass) = match &item.kind {
        ItemKind::Glass(glass) => {
            let setup = GlassSetup::new(glass, canvas);
            (
                setup.rect,
                Some(GlassGeom {
                    footprint: setup.footprint,
                    blurred: setup.blurred(),
                }),
            )
        }
        ItemKind::Quad(quad) => (quad_pixel_bounds(quad), None),
        ItemKind::Custom(custom) => (custom.bounds(), None),
    };
    Some(PlanItem {
        id: item.id,
        z: item.z,
        seq: item.seq,
        bounds,
        glass,
    })
}

/// `bounds` clipped to the destination `view` and to `region`, in canvas pixels.
fn clip(view: View, bounds: Rect, region: Option<Rect>) -> Option<Rect> {
    let bounds = match region {
        Some(region) => plan::intersect(bounds, region)?,
        None => bounds,
    };
    plan::intersect(
        bounds,
        Rect {
            x: view.origin[0],
            y: view.origin[1],
            w: view.size[0],
            h: view.size[1],
        },
    )
}

fn paint_view(view: View, bounds: Rect, region: Option<Rect>) -> PaintView {
    PaintView {
        origin: view.origin,
        size: view.size,
        scissor: clip(view, bounds, region).unwrap_or(Rect {
            x: bounds.x,
            y: bounds.y,
            w: 0,
            h: 0,
        }),
    }
}

fn texture_view(texture: &wgpu::Texture) -> wgpu::TextureView {
    texture.create_view(&wgpu::TextureViewDescriptor::default())
}

fn pass_labels(plan: &Plan) -> Vec<PassLabel> {
    let ordinal = |id: ItemId| plan.glass.iter().position(|g| g.id == id).unwrap_or(0);
    let mut labels = Vec::with_capacity(plan.pass_count());
    for step in &plan.steps {
        match step {
            Step::Blur { glass } => {
                let n = ordinal(*glass);
                labels.push(format!("blur H #{n}"));
                labels.push(format!("blur V #{n}"));
            }
            Step::Snapshot { .. } => {}
            Step::WorkPass { .. } => labels.push("work".to_string()),
            Step::TargetPass { .. } => labels.push("target".to_string()),
        }
    }
    labels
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
            passes: Vec::new(),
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
        });
        self.dirty.plan = true;
        self.dirty.frame = true;
        id
    }

    /// Removes an item and frees its GPU state. An unknown id does nothing.
    pub fn remove(&mut self, id: ItemId) {
        if let Some(index) = self.items.iter().position(|item| item.id == id) {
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
    /// write per destination; a move, a resize or a blur change re-plans. An unknown id or
    /// a non-glass item does nothing.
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

    /// Replaces a quad. Equal values do nothing; a look change (fill, radius, image,
    /// opacity above 0 to opacity above 0) costs one uniform write, and a new bind group when
    /// the image changed; a move, a resize, or opacity to or from 0 re-plans. A quad that is
    /// not in the draw order before or after (hidden, opacity 0, no area) asks for no frame.
    /// An unknown id or a non-quad item does nothing.
    pub fn set_quad(&mut self, id: ItemId, quad: &Quad) {
        let Some(item) = self.item_mut(id) else {
            return;
        };
        let ItemKind::Quad(old) = &mut item.kind else {
            return;
        };
        if same_quad(old, quad) {
            return;
        }
        let replan = quad_draws(old) != quad_draws(quad)
            || quad_pixel_bounds(old) != quad_pixel_bounds(quad);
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
        self.items.iter().find(|item| item.id == id)
    }

    fn item_mut(&mut self, id: ItemId) -> Option<&mut Item> {
        self.items.iter_mut().find(|item| item.id == id)
    }

    // ---- prepare ----

    /// Brings the GPU state up to date. Returns `true` when a frame must be drawn (call an
    /// `encode_*` method) and `false` when nothing changed. On an error nothing changed and
    /// the scene stays dirty, so fix the cause and call again.
    pub fn prepare(&mut self, gpu: &Gpu) -> Result<bool, SceneError> {
        self.stats = PrepareStats {
            passes: self.stats.passes,
            dependent_glass: self.stats.dependent_glass,
            work_region: self.stats.work_region,
            ..PrepareStats::default()
        };
        if !self.dirty.plan && !self.dirty.frame {
            return Ok(false);
        }
        if self.dirty.plan {
            self.replan(gpu)?;
            self.dirty.plan = false;
        } else {
            // A look-only change can still point a quad at an image that is gone (or is
            // another scene's): refuse it before anything is written, like a re-plan does.
            self.check_images(|item| item.uniforms_dirty)?;
            self.write_dirty_uniforms(gpu);
        }
        self.prepare_custom(gpu);
        self.dirty.frame = false;
        Ok(true)
    }

    /// Look values changed, nothing else: one uniform write per destination of each changed
    /// glass item, one write (and a new bind group for a new image) for a quad. An item
    /// outside the draw order keeps its flag until it is back in.
    fn write_dirty_uniforms(&mut self, gpu: &Gpu) {
        let mut items = std::mem::take(&mut self.items);
        let mut stats = self.stats;
        for item in items
            .iter_mut()
            .filter(|item| in_order(item) && item.uniforms_dirty)
        {
            match (&item.kind, &mut item.gpu) {
                (ItemKind::Glass(glass), ItemGpu::Glass(state)) => {
                    self.write_glass_uniforms(&gpu.queue, glass, state, &mut stats);
                    state.written_gen = self.uniform_gen;
                    item.uniforms_dirty = false;
                }
                (ItemKind::Quad(quad), ItemGpu::Quad(state)) => {
                    self.sync_quad(gpu, quad, state, true, &mut stats);
                    item.uniforms_dirty = false;
                }
                _ => {}
            }
        }
        self.items = items;
        self.stats = stats;
    }

    fn validate(&self) -> Result<(), SceneError> {
        if let SceneOutput::Composite { target } = &self.output {
            if [target.width(), target.height()] != self.canvas {
                return Err(SceneError::BadCompositeTarget(
                    "size differs from the canvas",
                ));
            }
            if target.format() != FORMAT {
                return Err(SceneError::BadCompositeTarget("format is not Rgba8Unorm"));
            }
            let needed = wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC;
            if !target.usage().contains(needed) {
                return Err(SceneError::BadCompositeTarget(
                    "needs RENDER_ATTACHMENT, TEXTURE_BINDING and COPY_SRC",
                ));
            }
        }
        for item in self.items.iter().filter(|item| in_order(item)) {
            match &item.kind {
                ItemKind::Glass(glass) => {
                    let rect = glass.draw_rect();
                    if plan::is_empty(rect) {
                        return Err(SceneError::GlassEmpty { id: item.id });
                    }
                    let inside = rect.x >= 0
                        && rect.y >= 0
                        && i64::from(rect.x) + i64::from(rect.w) <= i64::from(self.canvas[0])
                        && i64::from(rect.y) + i64::from(rect.h) <= i64::from(self.canvas[1]);
                    if !inside {
                        return Err(SceneError::GlassOutsideCanvas { id: item.id });
                    }
                }
                ItemKind::Quad(_) | ItemKind::Custom(_) => {}
            }
        }
        self.check_images(|_| true)
    }

    /// `UnknownImage` for the first quad in the draw order, among those `wanted` selects,
    /// that references an image this scene does not hold.
    fn check_images(&self, wanted: impl Fn(&Item) -> bool) -> Result<(), SceneError> {
        for item in self
            .items
            .iter()
            .filter(|item| in_order(item) && wanted(item))
        {
            if let ItemKind::Quad(quad) = &item.kind {
                if let Some(id) = quad.image.filter(|&id| self.image(id).is_none()) {
                    return Err(SceneError::UnknownImage { id });
                }
            }
        }
        Ok(())
    }

    fn plan_mode(&self) -> PlanMode {
        match &self.output {
            SceneOutput::Composite { .. } => PlanMode::Composite,
            SceneOutput::Layer { clear, .. } => PlanMode::Layer {
                clear_transparent: *clear == wgpu::Color::TRANSPARENT,
            },
        }
    }

    /// Layer mode with a layer that does not start at the canvas origin: `W` is canvas-sized,
    /// so a glass item needs a second uniform (origin) for it.
    fn separate_work(&self) -> bool {
        matches!(&self.output, SceneOutput::Layer { origin, .. } if *origin != [0, 0])
    }

    fn replan(&mut self, gpu: &Gpu) -> Result<(), SceneError> {
        self.validate()?;
        let canvas = self.canvas;
        let mut planned: Vec<PlanItem> = self
            .items
            .iter()
            .filter_map(|item| plan_item(item, canvas))
            .collect();
        plan::sort_items(&mut planned);
        self.plan = plan::plan(canvas, self.plan_mode(), &planned);
        self.stats.replanned = true;

        let view = output_view(&self.output);
        if self.target.view() != view {
            self.target.set_view(&gpu.queue, view);
            self.stats.buffers_written += 1;
        }
        self.ensure_work(gpu);

        let mut items = std::mem::take(&mut self.items);
        let mut stats = self.stats;
        for item in items.iter_mut().filter(|item| in_order(item)) {
            self.refresh_item(gpu, item, &mut stats);
        }
        self.items = items;

        stats.passes = self.plan.pass_count() as u32;
        stats.dependent_glass = self
            .plan
            .glass
            .iter()
            .filter(|g| g.source != Source::Backdrop)
            .count() as u32;
        stats.work_region = self.plan.work_region;
        self.stats = stats;
        self.passes = pass_labels(&self.plan);
        Ok(())
    }

    /// Layer mode with a dependent glass: `W` exists, is canvas-sized and its blit reads the
    /// current backdrop. `W` is kept when it is not needed any more.
    fn ensure_work(&mut self, gpu: &Gpu) {
        let needed =
            matches!(self.output, SceneOutput::Layer { .. }) && self.plan.work_region.is_some();
        if !needed {
            return;
        }
        let canvas = self.canvas;
        let backdrop_view = texture_view(&self.backdrop);
        let fits = self
            .work
            .as_ref()
            .is_some_and(|w| [w.texture.width(), w.texture.height()] == canvas);
        if !fits {
            let texture = gpu.target("scene work", canvas[0], canvas[1]);
            let binding = ViewBinding::new(
                &self.pipelines.content,
                &gpu.device,
                View {
                    origin: [0, 0],
                    size: canvas,
                },
            );
            self.work = Some(Work {
                view: texture_view(&texture),
                texture,
                binding,
                blit: self.pipelines.blit.bind(&gpu.device, &backdrop_view),
                blit_epoch: self.epoch,
            });
            self.stats.textures_created += 1;
            self.stats.work_allocated = true;
        }
        if let Some(work) = self.work.as_mut() {
            if work.blit_epoch != self.epoch {
                work.blit = self.pipelines.blit.bind(&gpu.device, &backdrop_view);
                work.blit_epoch = self.epoch;
            }
        }
    }

    /// The texture a dependent glass reads: `T` in Composite mode, `W` in Layer mode.
    fn composite_so_far(&self) -> Option<&wgpu::Texture> {
        match &self.output {
            SceneOutput::Composite { target } => Some(target),
            SceneOutput::Layer { .. } => self.work.as_ref().map(|w| &w.texture),
        }
    }

    // ---- per-item GPU state ----

    fn refresh_item(&self, gpu: &Gpu, item: &mut Item, stats: &mut PrepareStats) {
        let Item {
            id,
            kind,
            gpu: slot,
            uniforms_dirty,
            ..
        } = item;
        match kind {
            ItemKind::Glass(glass) => {
                let Some(glass_plan) = self.plan.glass_plan(*id).copied() else {
                    return;
                };
                let old = match std::mem::replace(slot, ItemGpu::None) {
                    ItemGpu::Glass(state) => Some(*state),
                    _ => None,
                };
                let (mut state, fresh) = self.build_glass(gpu, glass, glass_plan, old, stats);
                if fresh || *uniforms_dirty || state.written_gen != self.uniform_gen {
                    self.write_glass_uniforms(&gpu.queue, glass, &state, stats);
                    state.written_gen = self.uniform_gen;
                }
                *uniforms_dirty = false;
                *slot = ItemGpu::Glass(Box::new(state));
            }
            ItemKind::Quad(quad) => {
                let (mut state, fresh) = match std::mem::replace(slot, ItemGpu::None) {
                    ItemGpu::Quad(state) => (*state, false),
                    _ => (self.create_quad(gpu, quad), true),
                };
                self.sync_quad(gpu, quad, &mut state, fresh || *uniforms_dirty, stats);
                *uniforms_dirty = false;
                *slot = ItemGpu::Quad(Box::new(state));
            }
            ItemKind::Custom(custom) => {
                *slot = ItemGpu::Custom(CustomGpu {
                    bounds: custom.bounds(),
                });
            }
        }
    }

    /// A quad binding bound to the quad's image (or the white texture), uniform not yet
    /// written.
    fn create_quad(&self, gpu: &Gpu, quad: &Quad) -> QuadGpu {
        let entry = quad.image.and_then(|id| self.image(id));
        QuadGpu {
            binding: self
                .pipelines
                .content
                .quad_binding(&gpu.device, entry.map(|e| &e.image)),
            image: entry.map(|e| (e.id, e.version)),
        }
    }

    /// Brings a quad binding up to date: a new bind group when the image or its pixels
    /// changed, then one uniform write when that happened or `write` is set.
    fn sync_quad(
        &self,
        gpu: &Gpu,
        quad: &Quad,
        state: &mut QuadGpu,
        write: bool,
        stats: &mut PrepareStats,
    ) {
        let entry = quad.image.and_then(|id| self.image(id));
        let wanted = entry.map(|e| (e.id, e.version));
        let mut write = write;
        if state.image != wanted {
            state.binding.set_image(
                &self.pipelines.content,
                &gpu.device,
                entry.map(|e| &e.image),
            );
            state.image = wanted;
            write = true;
        }
        if write {
            state.binding.write(&gpu.queue, &quad_params(quad));
            stats.buffers_written += 1;
        }
    }

    /// Calls `prepare` of every custom item in the draw order with the destinations it is
    /// painted into: the output target, and `W` when a work pass draws it.
    fn prepare_custom(&mut self, gpu: &Gpu) {
        let mut items = std::mem::take(&mut self.items);
        let target = self.target.view();
        let work_view = View {
            origin: [0, 0],
            size: self.canvas,
        };
        for item in items.iter_mut().filter(|item| in_order(item)) {
            let (ItemKind::Custom(custom), ItemGpu::Custom(planned)) = (&mut item.kind, &item.gpu)
            else {
                continue;
            };
            let in_work = self.plan.steps.iter().any(
                |step| matches!(step, Step::WorkPass { draws, .. } if draws.contains(&item.id)),
            );
            let mut views = vec![paint_view(target, planned.bounds, None)];
            if in_work {
                views.push(paint_view(work_view, planned.bounds, self.plan.work_region));
            }
            if custom.prepare(gpu, &views) {
                self.stats.custom_updated += 1;
            }
        }
        self.items = items;
    }

    /// Reuses `old` when its textures still fit, otherwise builds the blur chain or snapshot
    /// the plan asks for. Returns the state and whether it holds new buffers (uniforms must
    /// then be written).
    fn build_glass(
        &self,
        gpu: &Gpu,
        glass: &GlassItem,
        glass_plan: GlassPlan,
        old: Option<GlassGpu>,
        stats: &mut PrepareStats,
    ) -> (GlassGpu, bool) {
        let setup = GlassSetup::new(glass, self.canvas);
        let key = GlassKey {
            epoch: self.epoch,
            rect: setup.rect,
            sigma_bits: setup.sigma.to_bits(),
            decimation: setup.decimation,
            source: glass_plan.source,
            snapshot: (glass_plan.source == Source::Snapshot).then_some(setup.footprint),
        };
        let (mut state, mut fresh) = match old {
            Some(state) if state.key == key => (state, false),
            _ => (self.create_glass(gpu, key, stats), true),
        };
        if glass_plan.to_work && self.separate_work() && state.work.is_none() {
            state.work = Some(self.dest_binding(&gpu.device, &state.source));
            fresh = true;
        }
        (state, fresh)
    }

    fn create_glass(&self, gpu: &Gpu, key: GlassKey, stats: &mut PrepareStats) -> GlassGpu {
        let sigma = f32::from_bits(key.sigma_bits);
        let whole = Rect {
            x: 0,
            y: 0,
            w: self.canvas[0],
            h: self.canvas[1],
        };
        let mut blur = None;
        let mut snapshot = None;
        let (source, blur_region) = if sigma > 0.0 {
            // Canvas-sized sources (`B`, `T`, `W`), so equal pixels in give equal blur out.
            let from = match key.source {
                Source::Composite => self.composite_so_far().unwrap_or(&self.backdrop),
                Source::Backdrop | Source::Snapshot => &self.backdrop,
            };
            let chain = BlurChain::with_pipeline(
                gpu,
                &self.pipelines.blur,
                from,
                key.rect,
                sigma,
                key.decimation,
            );
            stats.textures_created += chain.texture_count();
            let out = (texture_view(chain.output()), chain.region);
            blur = Some(chain);
            out
        } else if let Some(footprint) = key.snapshot {
            let texture = gpu.target("glass snapshot", footprint.w, footprint.h);
            stats.textures_created += 1;
            let out = (texture_view(&texture), footprint);
            snapshot = Some(texture);
            out
        } else {
            (texture_view(&self.backdrop), whole)
        };
        GlassGpu {
            key,
            blur,
            snapshot,
            target: self.dest_binding(&gpu.device, &source),
            work: None,
            source,
            blur_region,
            written_gen: u64::MAX,
        }
    }

    fn dest_binding(&self, device: &wgpu::Device, source: &wgpu::TextureView) -> DestBinding {
        let uniforms = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("glass uniforms"),
            size: GLASS_UNIFORM_BYTES,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        // The write pipeline has an equal layout, so the same bind group serves both.
        let glass = &self.pipelines.glass_blend;
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("glass"),
            layout: &glass.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uniforms.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&glass.sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(source),
                },
            ],
        });
        DestBinding {
            uniforms,
            bind_group,
        }
    }

    /// One `write_buffer` per destination: the packed look with `origin = draw_rect.xy -
    /// destination origin`, as `GlassRenderer::update_uniforms` does for its own target.
    fn write_glass_uniforms(
        &self,
        queue: &wgpu::Queue,
        glass: &GlassItem,
        state: &GlassGpu,
        stats: &mut PrepareStats,
    ) {
        let rect = glass.draw_rect();
        let write = |binding: &DestBinding, origin: [i32; 2], stats: &mut PrepareStats| {
            // The glass uniform, 208 bytes: `origin` is the draw rect's position in the
            // destination.
            let data = glass.params.pack(
                rect,
                [(rect.x - origin[0]) as f32, (rect.y - origin[1]) as f32],
                self.canvas,
                state.blur_region,
            );
            queue.write_buffer(&binding.uniforms, 0, bytemuck::cast_slice(&data));
            stats.buffers_written += 1;
        };
        write(&state.target, self.target.view().origin, stats);
        if let Some(work) = &state.work {
            write(work, [0, 0], stats);
        }
    }

    // ---- encode ----

    /// One label per timed render pass, in encode order (`"blur H #0"`, `"blur V #0"`,
    /// `"work"`, `"target"`). Copies are not timed. Valid after `prepare`.
    pub fn passes(&self) -> &[PassLabel] {
        &self.passes
    }

    pub fn stats(&self) -> PrepareStats {
        self.stats
    }

    /// Records a frame onto the registered Composite target, which holds the backdrop on
    /// entry. Call after a `prepare` that returned `true`. `ts` is a query set and the first
    /// slot: the `n`-th render pass writes slots `2n` and `2n + 1` from there.
    ///
    /// # Panics
    /// When the scene output is not `SceneOutput::Composite`.
    pub fn encode_composite(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        ts: Option<(&wgpu::QuerySet, u32)>,
    ) {
        let Some(view) = &self.composite_view else {
            panic!("encode_composite needs SceneOutput::Composite");
        };
        self.encode(encoder, view, ts);
    }

    /// Records a frame into `target`, a view of the layer texture, cleared first. Same
    /// contract as `encode_composite`.
    ///
    /// # Panics
    /// When the scene output is not `SceneOutput::Layer`.
    pub fn encode_layer(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        ts: Option<(&wgpu::QuerySet, u32)>,
    ) {
        assert!(
            matches!(self.output, SceneOutput::Layer { .. }),
            "encode_layer needs SceneOutput::Layer"
        );
        self.encode(encoder, target, ts);
    }

    fn encode(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        ts: Option<(&wgpu::QuerySet, u32)>,
    ) {
        // Index of the next render pass; slots `2n` and `2n + 1` belong to it.
        let mut n = 0u32;
        for step in &self.plan.steps {
            match step {
                Step::Blur { glass } => {
                    if let Some(chain) = self.glass_gpu(*glass).and_then(|g| g.blur.as_ref()) {
                        chain.encode(encoder, ts.map(|(queries, base)| (queries, base + 2 * n)));
                    }
                    n += 2;
                }
                Step::Snapshot { glass } => self.encode_snapshot(encoder, *glass),
                Step::WorkPass { blit, draws } => {
                    if let (Some(work), Some(region)) = (&self.work, self.plan.work_region) {
                        let mut pass = begin_pass(
                            encoder,
                            "scene work",
                            &work.view,
                            wgpu::LoadOp::Load,
                            timestamp_writes(ts, n),
                        );
                        if *blit {
                            self.pipelines
                                .blit
                                .draw(&mut pass, &work.binding, &work.blit, region);
                        }
                        for id in draws {
                            self.draw_item(&mut pass, *id, Dest::Work(region));
                        }
                    }
                    n += 1;
                }
                Step::TargetPass { clear, draws } => {
                    let load = match (&self.output, clear) {
                        (SceneOutput::Layer { clear: colour, .. }, true) => {
                            wgpu::LoadOp::Clear(*colour)
                        }
                        _ => wgpu::LoadOp::Load,
                    };
                    let mut pass = begin_pass(
                        encoder,
                        "scene target",
                        target,
                        load,
                        timestamp_writes(ts, n),
                    );
                    for id in draws {
                        self.draw_item(&mut pass, *id, Dest::Target);
                    }
                    n += 1;
                }
            }
        }
    }

    fn glass_gpu(&self, id: ItemId) -> Option<&GlassGpu> {
        match &self.item(id)?.gpu {
            ItemGpu::Glass(state) => Some(state),
            _ => None,
        }
    }

    /// Copies the composite so far over the footprint of an unblurred dependent glass.
    fn encode_snapshot(&self, encoder: &mut wgpu::CommandEncoder, id: ItemId) {
        let Some(state) = self.glass_gpu(id) else {
            return;
        };
        let (Some(texture), Some(footprint), Some(source)) =
            (&state.snapshot, state.key.snapshot, self.composite_so_far())
        else {
            return;
        };
        encoder.copy_texture_to_texture(
            wgpu::TexelCopyTextureInfo {
                texture: source,
                mip_level: 0,
                origin: wgpu::Origin3d {
                    x: footprint.x as u32,
                    y: footprint.y as u32,
                    z: 0,
                },
                aspect: wgpu::TextureAspect::All,
            },
            texture.as_image_copy(),
            wgpu::Extent3d {
                width: footprint.w,
                height: footprint.h,
                depth_or_array_layers: 1,
            },
        );
    }

    /// Records the draw of one item into a pass on `dest`.
    fn draw_item(&self, pass: &mut wgpu::RenderPass<'_>, id: ItemId, dest: Dest) {
        let Some(item) = self.item(id) else {
            return;
        };
        match (&item.kind, &item.gpu) {
            (ItemKind::Glass(glass), _) => self.draw_glass(pass, glass, &item.gpu, id, dest),
            (ItemKind::Quad(quad), ItemGpu::Quad(state)) => {
                let (view, bounds) = match dest {
                    Dest::Target => (&self.target, Some(quad_pixel_bounds(quad))),
                    Dest::Work(region) => match &self.work {
                        Some(work) => (
                            &work.binding,
                            plan::intersect(quad_pixel_bounds(quad), region),
                        ),
                        None => return,
                    },
                };
                let Some(bounds) = bounds.filter(|&b| view.view().scissor(b).is_some()) else {
                    return;
                };
                reset_viewport(pass, view.view());
                self.pipelines
                    .content
                    .draw(pass, view, &state.binding, bounds);
            }
            (ItemKind::Custom(custom), ItemGpu::Custom(planned)) => {
                let (view, region, index) = match dest {
                    Dest::Target => (self.target.view(), None, 0),
                    Dest::Work(region) => match &self.work {
                        Some(work) => (work.binding.view(), Some(region), 1),
                        None => return,
                    },
                };
                let Some(scissor) =
                    clip(view, planned.bounds, region).and_then(|b| view.scissor(b))
                else {
                    return;
                };
                reset_viewport(pass, view);
                pass.set_scissor_rect(scissor[0], scissor[1], scissor[2], scissor[3]);
                custom.paint(pass, index);
            }
            _ => {}
        }
    }

    /// One glass draw: viewport = draw rect in destination pixels (so the shader sees the
    /// same fragment coordinates as in a `GlassRenderer` frame), scissor = draw rect clipped
    /// to the destination (and to `D` in `W`).
    fn draw_glass(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        glass: &GlassItem,
        slot: &ItemGpu,
        id: ItemId,
        dest: Dest,
    ) {
        let (ItemGpu::Glass(state), Some(glass_plan)) = (slot, self.plan.glass_plan(id)) else {
            return;
        };
        let rect = glass.draw_rect();
        let (view, bounds, pipeline, binding) = match dest {
            Dest::Work(region) => {
                let (Some(work), Some(bounds)) = (&self.work, plan::intersect(rect, region)) else {
                    return;
                };
                let binding = match (&state.work, self.separate_work()) {
                    (Some(separate), true) => separate,
                    _ => &state.target,
                };
                (
                    work.binding.view(),
                    bounds,
                    &self.pipelines.glass_blend,
                    binding,
                )
            }
            Dest::Target => {
                let pipeline = if glass_plan.write_target {
                    &self.pipelines.glass_write
                } else {
                    &self.pipelines.glass_blend
                };
                (self.target.view(), rect, pipeline, &state.target)
            }
        };
        let Some(scissor) = view.scissor(bounds) else {
            return;
        };
        pass.set_viewport(
            (rect.x - view.origin[0]) as f32,
            (rect.y - view.origin[1]) as f32,
            rect.w as f32,
            rect.h as f32,
            0.0,
            1.0,
        );
        pass.set_scissor_rect(scissor[0], scissor[1], scissor[2], scissor[3]);
        pass.set_pipeline(&pipeline.pipeline);
        pass.set_bind_group(0, &binding.bind_group, &[]);
        pass.draw(0..3, 0..1);
    }
}

/// A glass draw leaves its own viewport set; content draws use the whole destination.
fn reset_viewport(pass: &mut wgpu::RenderPass<'_>, view: View) {
    pass.set_viewport(0.0, 0.0, view.size[0] as f32, view.size[1] as f32, 0.0, 1.0);
}

fn begin_pass<'e>(
    encoder: &'e mut wgpu::CommandEncoder,
    label: &str,
    view: &wgpu::TextureView,
    load: wgpu::LoadOp<wgpu::Color>,
    timestamps: Option<wgpu::RenderPassTimestampWrites<'_>>,
) -> wgpu::RenderPass<'e> {
    encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some(label),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                load,
                store: wgpu::StoreOp::Store,
            },
        })],
        depth_stencil_attachment: None,
        timestamp_writes: timestamps,
        occlusion_query_set: None,
        multiview_mask: None,
    })
}

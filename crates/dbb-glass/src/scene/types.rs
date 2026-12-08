//! The public types of the scene: pipelines, output, items, errors and prepare statistics.

use crate::{
    arena::UniformArena,
    blur::BlurPipeline,
    content::{BlitPipeline, ContentPipeline, ImageError},
    geom::{Rect, RectF},
    params::GlassParams,
    renderer::{GlassPipeline, OutputMode},
};

use super::{plan::ItemId, CustomPaint};
use crate::content::Fill;

/// Label of one timed render pass, in encode order (see [`Scene::passes`](crate::Scene::passes)).
pub type PassLabel = String;

// ---------------------------------------------------------------------------------------
// Public types
// ---------------------------------------------------------------------------------------

/// Every pipeline a scene needs, built once per device and shared by any number of scenes.
#[derive(Clone)]
pub struct LayerPipelines {
    /// Glass with premultiplied src-over blending (Composite target, `W`, blended Layer).
    pub(super) glass_blend: GlassPipeline,
    /// Glass written as-is (Layer target cleared to transparent, nothing underneath).
    pub(super) glass_write: GlassPipeline,
    pub(super) blur: BlurPipeline,
    pub(super) content: ContentPipeline,
    pub(super) blit: BlitPipeline,
    /// The uniforms of every item of every scene on the device: a frame's writes are one upload per page
    /// (`Scene::prepare`).
    pub(super) arena: UniformArena,
}

impl LayerPipelines {
    /// The queue fills the shared 1x1 white texture of the content pipeline, and uploads the uniform of a new
    /// quad outside a `prepare`.
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        let arena = UniformArena::new(device);
        let content = ContentPipeline::with_arena(device, queue, &arena);
        let blit = BlitPipeline::new(device, &content);
        Self {
            glass_blend: GlassPipeline::new(device, OutputMode::Composite),
            glass_write: GlassPipeline::new(device, OutputMode::Layer),
            blur: BlurPipeline::with_arena(device, &arena),
            content,
            blit,
            arena,
        }
    }
}

/// Where a frame is drawn.
#[derive(Clone, PartialEq, Debug)]
pub enum SceneOutput {
    /// Draw onto a canvas-sized `FORMAT` texture that holds the backdrop on entry. The
    /// texture needs `RENDER_ATTACHMENT | TEXTURE_BINDING | COPY_SRC` (`Gpu::target` has all
    /// three).
    Composite {
        /// The canvas-sized texture drawn onto.
        target: wgpu::Texture,
    },
    /// Draw a layer whose top-left pixel sits at canvas pixel `origin`, cleared to `clear`
    /// first. Transparent black allows the no-blend glass write. The target view is given
    /// to [`Scene::encode_layer`](crate::Scene::encode_layer).
    Layer {
        /// Canvas pixel of the layer's top-left texel.
        origin: [i32; 2],
        /// Size of the layer texture in px.
        size: [u32; 2],
        /// Clear colour of the layer; `wgpu::Color::TRANSPARENT` for a premultiplied overlay.
        clear: wgpu::Color,
    },
}

/// A glass item: the glass look placed by an integer centre (canvas pixels), as
/// `GlassRenderer` does. Its draw rect (`GlassParams::draw_rect`) must lie fully inside the
/// canvas. Give glass items distinct `z` values: with equal `z` the one inserted first is
/// "below".
#[derive(Clone, Debug)]
pub struct GlassItem {
    /// Centre of the glass on the canvas, px.
    pub centre: [i32; 2],
    /// The look and the size of the glass.
    pub params: GlassParams,
}

/// Identifies an image added with [`Scene::add_image`](crate::Scene::add_image). Never reused within a scene, and only
/// valid in that scene: another scene does not know it (`SceneError::UnknownImage`).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct ImageId {
    /// The scene that made it (`Scene::scene_tag`).
    pub(super) scene: u32,
    /// Position among the images of that scene.
    pub(super) index: u32,
}

/// The one content kind: a rounded rect, filled, optionally textured.
/// Pixel = image texel (white when `image` is `None`) * fill * coverage * opacity.
///
/// The rect is in canvas pixels, anti-aliased at its edges; the image is stretched over it
/// (one texel per pixel when the rect is integer-aligned and as big as the image). An item
/// with opacity 0, or a rect without area, draws nothing and causes no dependency.
#[derive(Clone, PartialEq, Debug)]
pub struct Quad {
    /// Placement on the canvas, px.
    pub rect: RectF,
    /// Also clips the image (rounded icons); the shader clamps it to half the shorter side.
    pub corner_radius_px: f32,
    /// `Fill::Solid([1.0; 4])` for an untinted image.
    pub fill: Fill,
    /// The image drawn in the rect; `None` draws the fill alone.
    pub image: Option<ImageId>,
    /// Multiplies the whole quad, 0..1. 0 draws nothing and causes no dependency.
    pub opacity: f32,
}

/// What an item is. Extensible: new kinds are added as variants.
#[non_exhaustive]
pub enum ItemKind {
    /// A glass panel, see [`GlassItem`].
    Glass(GlassItem),
    /// Filled and optionally textured content, see [`Quad`].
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

/// Why a scene call or [`Scene::prepare`](crate::Scene::prepare) refused. The scene stays as it was, so fix the cause
/// and call again.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[non_exhaustive]
pub enum SceneError {
    /// A visible glass item's draw rect is not fully inside the canvas.
    GlassOutsideCanvas {
        /// The offending item.
        id: ItemId,
    },
    /// A visible glass item has an empty draw rect (size and margin round to 0).
    GlassEmpty {
        /// The offending item.
        id: ItemId,
    },
    /// The Composite target is not a canvas-sized `FORMAT` texture with the needed usages.
    BadCompositeTarget(&'static str),
    /// No image of this scene has this id (removed, or made by another scene). `prepare`
    /// returns it for a drawn quad that references one, whether the quad is new or only
    /// changed its look.
    UnknownImage {
        /// The unknown image.
        id: ImageId,
    },
    /// `remove_image`: a quad still references the image.
    ImageInUse {
        /// The image that is still used.
        id: ImageId,
    },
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
    /// Uniform writes into the arena's CPU copy (one upload per arena page at the end of `prepare`).
    pub buffers_written: u32,
    /// Textures created (a blur chain counts two, three when it decimates; `W` and a snapshot
    /// one each).
    pub textures_created: u32,
    /// Buffers, textures and bind groups created for glass items: blur chains, snapshots and
    /// destination bindings (not quads, not `W`). 0 for a move or resize of a blurred glass
    /// that fits its reserve.
    pub gpu_objects_created: u32,
    /// Blur chains moved or resized in place (uniform writes, no allocation).
    pub blur_retargeted: u32,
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

// ---- GlassParams access ----
//
// Every read of `GlassParams` in the scene is in this block (`GlassItem::draw_rect`,
// `GlassSetup`, `same_glass`) and in `write_glass_uniforms` (`GlassParams::pack`), so a change
// to the fields touches only those.

impl GlassItem {
    /// The rect the glass rasterises: its size plus the resolved margin, centred on `centre`
    /// (see [`GlassParams::draw_rect`]). It must lie inside the canvas.
    pub fn draw_rect(&self) -> Rect {
        self.params.draw_rect(self.centre)
    }
}

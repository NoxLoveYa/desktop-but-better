//! Liquid Glass-inspired renderer as a library: parameters, the blur chain, the glass pass and
//! the reference port. The `glass-lab` binary (headless PNG renders and benchmarks) and
//! the `glass-preview` tool both build on this, so there is one source of the shaders and
//! of the parameter packing.
//!
//! The crate root re-exports what a consumer needs; every module stays `pub` for the less
//! common items. There is no prelude.
//!
//! The `reference` feature (off by default) adds the `reference` module: the port of the
//! original web demo's renderer, which glass-lab and glass-preview use to compare looks.

#![forbid(unsafe_code)]

pub mod blur;
pub mod content;
pub mod geom;
// temporary: spikes/live-backdrop still uses this path; remove in WP-L
#[doc(hidden)]
pub mod glass {
    pub use crate::renderer::{GlassPipeline, GlassRenderer, OutputMode};
}
pub mod gpu;
pub mod params;
#[cfg(feature = "reference")]
pub mod reference;
pub mod renderer;
pub mod scene;
pub mod scheme;
pub mod shape;
pub mod timer;

pub use wgpu;

pub use blur::BlurPipeline;
pub use content::{Alpha, ContentImage, Fill, ImageError};
pub use geom::{Rect, RectF};
pub use gpu::{Gpu, GpuError, FORMAT};
pub use params::{GlassParams, ParamError, Resolved};
#[cfg(feature = "reference")]
pub use reference::RefParams;
pub use renderer::{GlassPipeline, GlassRenderer, OutputMode};
pub use scene::{
    CustomPaint, GlassItem, ImageId, ItemId, ItemKind, LayerPipelines, PaintView, PrepareStats,
    Quad, Scene, SceneError, SceneOutput,
};
pub use scheme::{SchemeMode, SchemeState};
pub use shape::Shape;
pub use timer::PassTimer;

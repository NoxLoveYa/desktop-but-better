//! Content drawing for the glass layer scene: rounded-rect quads (solid or gradient fill,
//! optional RGBA image, opacity) and the blit that copies a backdrop texture into a target.
//!
//! Both pipelines draw one full-target triangle (the `vert_main` style of the glass pass)
//! and a scissor limits each draw. Group 0 is a [`View`] (which part of the canvas the
//! destination holds), group 1 is the per-item data. Everything is premultiplied alpha in
//! gamma space; quads blend with src-over, the blit writes as-is.
//!
//! Pure drawing blocks: no scene, no planning. The scene owns the bind groups and calls
//! [`ContentPipeline::draw`] and [`BlitPipeline::draw`] inside a render pass it began.
//!
//! This is the low-level layer: an application draws content with [`Scene`](crate::Scene)
//! and [`Quad`](crate::Quad), which wrap these types. Reach for them directly only to draw
//! quads without a scene (`tests/content` does).
//!
//! * `quad`: [`Fill`], [`QuadParams`] (the 80-byte uniform), [`View`], [`quad_bounds`].
//! * `image`: [`Alpha`], [`ImageError`], [`ContentImage`], premultiplying.
//! * `binding`: [`ViewBinding`] (group 0) and [`QuadBinding`] (group 1).
//! * `pipeline`: [`ContentPipeline`], [`BlitPipeline`] and [`BlitBinding`].

mod binding;
mod image;
mod pipeline;
mod quad;

pub use binding::{QuadBinding, ViewBinding};
pub use image::{premultiply_rgba8, Alpha, ContentImage, ImageError};
pub use pipeline::{BlitBinding, BlitPipeline, ContentPipeline};
pub use quad::{quad_bounds, Fill, QuadParams, View, QUAD_UNIFORM_SIZE, VIEW_UNIFORM_SIZE};

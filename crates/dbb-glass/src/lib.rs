//! A Liquid Glass-inspired glass renderer on wgpu: the glass look, its blur, and a z-ordered
//! scene that puts glass panels and sharp content (icons, text) in one frame. No Apple assets,
//! no Windows API, no `unsafe`: it builds anywhere wgpu does, and everything but the GPU
//! passes is plain CPU code with unit tests. The `glass-lab` tool (headless renders, checks,
//! benchmarks), the `glass-preview` tool and the future top bar and dock all build on it, so
//! the shaders and the parameter packing have one source.
//!
//! # The pipeline
//!
//! For each glass, one frame records these passes (the look itself is in
//! `docs/liquid-glass-look.md`, the scene in `docs/glass-layers.md`):
//!
//! 1. **Backdrop**: a texture holding the pixels behind the glass. The caller supplies it
//!    (a capture, a wallpaper, a procedural image) and says when its pixels change.
//! 2. **Pre-blur** ([`blur`]): a separable Gaussian over the glass's rect only, not the
//!    screen, at 1/1, 1/2, 1/4 or 1/8 resolution depending on the blur radius.
//! 3. **Glass pass** ([`renderer`]): one draw over the glass rect. It samples the blurred
//!    backdrop through a lens that bends the edge band, adds the veil, the edge light, the dark
//!    edge and the shadow, and writes premultiplied alpha.
//! 4. **Content** ([`content`]): quads drawn above the glass, sharp.
//!
//! A [`Scene`] runs this for any number of glass and content items in `z` order. A single glass
//! without content can use [`GlassRenderer`] directly.
//!
//! # Contract
//!
//! * **Pixels and format.** Coordinates are canvas pixels, y down. Every texture the library
//!   creates is [`FORMAT`] (`Rgba8Unorm`, no sRGB view), so blending and blur run on
//!   gamma-space values.
//! * **Premultiplied alpha.** Every pass outputs premultiplied colour and blends src-over.
//!   Images given as [`Alpha::Straight`] are premultiplied on upload; PNG output has to
//!   un-premultiply a layer.
//! * **Z order.** Items draw in ascending `(z, insertion order)`. A glass refracts and blurs
//!   everything below it: the backdrop and every item with a lower `z`. Content above it is
//!   sharp.
//! * **Outputs.** [`SceneOutput::Composite`] draws onto a copy of the backdrop;
//!   [`SceneOutput::Layer`] draws a transparent layer for a DirectComposition swap chain. A
//!   layer composited over the backdrop equals the Composite result.
//! * **Event-driven.** Nothing runs on its own. Setters mark state dirty,
//!   [`Scene::prepare`] returns `false` when nothing changed, and then no frame is recorded:
//!   an idle application costs no GPU work. Only a changed Appearance, blur scale, size or
//!   shadow setting rebuilds a blur chain; every other look change is one uniform write.
//! * **Errors.** Each domain has its own error enum ([`GpuError`], [`ParamError`],
//!   [`SceneError`], [`ImageError`]): hand-written and `#[non_exhaustive]`.
//!
//! # Example
//!
//! A glass over a backdrop with an icon above it, rendered to a texture (the complete program
//! is `examples/render_png.rs`; run it with `cargo run -p dbb-glass --example render_png`):
//!
//! ```no_run
//! use dbb_glass::{
//!     wgpu, Alpha, Fill, GlassItem, GlassParams, Gpu, ItemKind, LayerPipelines, Quad, RectF,
//!     Scene, SceneOutput,
//! };
//!
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! let gpu = Gpu::new(wgpu::Backends::PRIMARY)?;
//! let (w, h) = (640, 360);
//! let backdrop = gpu.upload_rgba8("backdrop", &vec![128; (w * h * 4) as usize], w, h);
//!
//! // Composite mode draws onto a texture that starts as a copy of the backdrop.
//! let target = gpu.target("target", w, h);
//! let mut encoder = gpu.device.create_command_encoder(&Default::default());
//! dbb_glass::gpu::copy_full(&mut encoder, &backdrop, &target);
//! gpu.queue.submit([encoder.finish()]);
//!
//! let pipelines = LayerPipelines::new(&gpu.device, &gpu.queue); // once per device
//! let mut scene = Scene::new(&gpu, &pipelines, &backdrop, SceneOutput::Composite { target: target.clone() });
//!
//! let params = GlassParams { size_px: [360.0, 120.0], corner_radius_px: 40.0, ..Default::default() };
//! scene.insert(0, ItemKind::Glass(GlassItem { centre: [320, 180], params }));
//!
//! let icon = scene.add_image(&gpu, &vec![255; 64 * 64 * 4], 64, 64, Alpha::Straight)?;
//! scene.insert(10, ItemKind::Quad(Quad {
//!     rect: RectF { x: 288.0, y: 148.0, w: 64.0, h: 64.0 },
//!     corner_radius_px: 14.0,
//!     fill: Fill::Solid([1.0; 4]),
//!     image: Some(icon),
//!     opacity: 1.0,
//! }));
//!
//! if scene.prepare(&gpu)? {
//!     let mut encoder = gpu.device.create_command_encoder(&Default::default());
//!     scene.encode_composite(&mut encoder, None);
//!     gpu.queue.submit([encoder.finish()]);
//! }
//! let pixels = gpu.read_rgba8(&target);
//! # let _ = pixels;
//! # Ok(())
//! # }
//! ```
//!
//! # Modules
//!
//! | module | what it is for |
//! |---|---|
//! | [`params`] | [`GlassParams`] (every look setting), [`Resolved`], the uniform packing |
//! | [`look`] | the one mapping from the `glass.*` settings to [`GlassParams`] (bars, menus, settings preview) |
//! | [`scene`] | [`Scene`] and its items; [`scene::plan`] is the pure planner |
//! | [`renderer`] | [`GlassRenderer`]: one glass without a scene |
//! | [`blur`] | the Gaussian pre-blur chain |
//! | [`content`] | quads, images and the blit: the low-level drawing blocks of the scene |
//! | [`gpu`] | [`Gpu`] (device, queue, error counter), texture helpers, pass building blocks |
//! | [`geom`] | [`Rect`], [`RectF`] and the rect algebra |
//! | [`shape`] | [`Shape`]: the glass silhouette for hit tests and measurements |
//! | [`scheme`] | light/dark scheme: backdrop luma, hysteresis, cross-fade |
//! | [`mode`] | the mode machine of a glass window: DWM glass or refraction, and every transition |
//! | [`timer`] | [`PassTimer`]: GPU time per pass |
//!
//! The crate root re-exports what a consumer needs, including [`wgpu`] itself so every
//! consumer uses one wgpu version; every module stays `pub` for the less common items. There is
//! no prelude: a glob import hides where a name comes from.
//!
//! # Features
//!
//! `reference` (off by default) adds the `reference` module: the port of the original web
//! demo's renderer, which glass-lab and glass-preview use to compare looks. The bars never
//! draw it.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

mod arena;
pub mod blur;
pub mod content;
pub mod geom;
pub mod gpu;
pub mod look;
pub mod mode;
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

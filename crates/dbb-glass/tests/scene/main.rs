//! GPU tests of the scene (tests 11 to 19 of docs/glass-layers.md): a `layers::Scene` with
//! glass, quad and custom items against `GlassRenderer` references and CPU paints, in
//! Composite and Layer mode.
//!
//! They fail when `Gpu::new` finds no adapter, because they must run on the owner's
//! machine. Every test also requires `gpu.error_count() == 0`.

mod support;

mod content_items;
mod custom;
mod errors;
mod events;
mod images;
mod layer_mode;
mod moving;
mod overlay;
mod single_glass;
mod stacking;

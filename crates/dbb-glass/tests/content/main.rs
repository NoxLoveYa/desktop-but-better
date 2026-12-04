//! GPU tests of the content primitives (test 20 of docs/glass-layers.md): quads and the
//! blit, drawn straight through `content::*` into small targets and read back.
//!
//! They fail when `Gpu::new` finds no adapter, because they must run on the owner's
//! machine. Every test also requires `gpu.error_count() == 0`.

mod blit;
mod quads;
mod support;

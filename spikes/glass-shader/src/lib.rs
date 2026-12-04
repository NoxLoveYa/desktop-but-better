//! Liquid Glass shader spike as a library: parameters, the blur chain, the glass pass and
//! the reference port. The `glass-shader` binary (headless PNG renders and benchmarks) and
//! the `glass-preview` tool both build on this, so there is one source of the shaders and
//! of the parameter packing.

pub mod blur;
pub mod content;
pub mod glass;
pub mod gpu;
pub mod layers;
pub mod params;
pub mod plan;
pub mod reference;

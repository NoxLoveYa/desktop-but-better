//! The GPU-only path from the capture session's D3D11 device into wgpu's D3D12 device.
//!
//! Windows.Graphics.Capture hands frames over as D3D11 textures on a device we create; the glass
//! renders on wgpu's DX12 device. Crossing through the CPU (staging texture, `Map`, `write_texture`)
//! costs a readback per frame; this path crosses on the GPU: the capture handler copies each frame
//! into a slot of a ring of shared NT-handle textures, signals a fence, and the glass queue waits
//! on that fence before it reads the slot ([`SharedRing`], [`GpuFrame`]).
//!
//! D3D11On12 (a capture pool on a device layered over wgpu's queue) would need no fence, but it
//! makes the capture runtime allocate its surfaces through the 11on12 layer (not a documented
//! configuration), puts every capture copy on wgpu's queue from a pool thread and couples wgpu's
//! resource state tracking to 11on12's acquire / release states, so it was not used.
//!
//! * [`copy_plan`]: which copies fill a slot, with the monitor's edge repeated outside the part of
//!   the region that is on the monitor.
//! * [`slots`]: the slot bookkeeping (pure, tested).
//! * [`ring`]: the shared textures, the fences and the frames.

mod copy_plan;
mod ring;
mod slots;

pub use copy_plan::fill_off_monitor;
pub use copy_plan::{plan_copies, CopyOp, CopySource};
pub use ring::{GpuFrame, GpuHandles, RingStats, SharedRing, Written, FORMAT};
pub use slots::SLOTS;

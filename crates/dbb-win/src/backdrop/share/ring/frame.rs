//! `GpuFrame`: a captured frame in GPU memory, one slot of the ring, owned by the glass until it is dropped.

use std::sync::{atomic::Ordering, Arc};

use super::SharedRing;
use crate::backdrop::{
    error::{BackdropError, Result},
    geometry::Region,
};

/// A captured frame in GPU memory: one slot of the ring, owned by the glass until it is dropped.
///
/// Reading it is [`copy_to`](Self::copy_to), or: [`wait_for_capture`](Self::wait_for_capture), a copy from
/// [`texture`](Self::texture), [`done_reading`](Self::done_reading), then `queue.submit`. The slot
/// goes back to the writer when the frame is dropped, so drop it after the submit.
pub struct GpuFrame {
    pub(super) ring: Arc<SharedRing>,
    pub(super) slot: usize,
    pub(super) ready: u64,
    /// The region the frame was captured for.
    pub region: Region,
    /// When the OS composed the frame, in `clock::qpc_100ns` units.
    pub time: i64,
    /// Counts the frames of the ring, from 1.
    pub seq: u64,
    pub(super) read_done: u64,
}

impl std::fmt::Debug for GpuFrame {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GpuFrame")
            .field("slot", &self.slot)
            .field("seq", &self.seq)
            .finish()
    }
}

impl GpuFrame {
    /// The slot's texture, `COPY_SRC` only.
    pub fn texture(&self) -> &wgpu::Texture {
        &self.ring.slots[self.slot].wgpu
    }

    /// Makes the next `queue.submit` wait, on the GPU, until the capture device has finished
    /// writing this frame.
    pub fn wait_for_capture(&self, queue: &wgpu::Queue) -> Result<()> {
        // SAFETY: the hal queue is only used to stage a fence wait; the guard is dropped at once.
        let hal = unsafe { queue.as_hal::<wgpu::hal::api::Dx12>() }.ok_or(
            BackdropError::Unsupported("the glass queue is not a DX12 queue"),
        )?;
        hal.add_wait_fence(self.ring.fence_a.clone(), self.ready);
        Ok(())
    }

    /// The whole read of this frame in one call: the next `queue.submit` waits for the capture device, runs the copy of
    /// `extent` from the slot into `dst` (recorded into `encoder`, which that submit must contain) and signals that the
    /// slot may be reused. A glass that draws in the same submit pays for one GPU packet less than one that submits the
    /// copy alone. Submit `encoder` before dropping the frame.
    pub fn copy_to(
        &mut self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        dst: wgpu::TexelCopyTextureInfo<'_>,
        extent: wgpu::Extent3d,
    ) -> Result<()> {
        // Both fences are queued before the copy is recorded: a failure leaves no copy behind on a slot that goes back
        // to the writer with `read_done = 0`.
        self.wait_for_capture(queue)?;
        self.done_reading(queue)?;
        encoder.copy_texture_to_texture(self.texture().as_image_copy(), dst, extent);
        Ok(())
    }

    /// Makes the next `queue.submit` signal fence B once its commands have run, and remembers the
    /// value: the writer waits for it before it reuses the slot. Call it after recording the last
    /// read of the slot, before submitting, and submit before dropping the frame.
    pub fn done_reading(&mut self, queue: &wgpu::Queue) -> Result<()> {
        // SAFETY: as in `wait_for_capture`.
        let hal = unsafe { queue.as_hal::<wgpu::hal::api::Dx12>() }.ok_or(
            BackdropError::Unsupported("the glass queue is not a DX12 queue"),
        )?;
        let value = self.ring.next_b.fetch_add(1, Ordering::Relaxed) + 1;
        hal.add_signal_fence(self.ring.fence_b.clone(), value);
        self.read_done = value;
        Ok(())
    }
}

impl Drop for GpuFrame {
    fn drop(&mut self) {
        self.ring.release(self.slot, self.read_done);
    }
}

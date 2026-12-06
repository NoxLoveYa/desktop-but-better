//! The ring of shared textures and the two shared fences, and the frame the glass takes from it.
//!
//! The `unsafe` here is COM calls and the hal wrapping, each with a SAFETY comment.

use std::sync::{
    atomic::{AtomicU64, Ordering},
    Arc, Mutex,
};

use windows::{
    core::{Interface, PCWSTR},
    Win32::{
        Foundation::{CloseHandle, HANDLE, LUID},
        Graphics::{
            Direct3D11::{
                ID3D11Device5, ID3D11DeviceContext4, ID3D11Fence, ID3D11Texture2D,
                D3D11_BIND_SHADER_RESOURCE, D3D11_BOX, D3D11_RESOURCE_MISC_SHARED,
                D3D11_RESOURCE_MISC_SHARED_NTHANDLE, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT,
            },
            Direct3D12::{ID3D12Device, ID3D12Fence, ID3D12Resource, D3D12_FENCE_FLAG_SHARED},
            Dxgi::{
                Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC},
                IDXGIResource1, DXGI_SHARED_RESOURCE_READ, DXGI_SHARED_RESOURCE_WRITE,
            },
        },
    },
};

use super::{
    copy_plan::{CopyOp, CopySource},
    slots::{Grant, SlotTable, SLOTS},
};
use crate::backdrop::{
    capture::{lock, D3d},
    error::{win32, BackdropError, Result},
    geometry::Region,
};

/// The BGRA format of captures; the glass's backdrop texture has the same one.
pub const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Bgra8Unorm;

/// `GENERIC_ALL`, the access mask of a shared fence handle.
const GENERIC_ALL: u32 = 0x1000_0000;

/// The glass's wgpu device: what a source needs to import textures into it. (The glass orders the
/// reads itself, through its own queue: [`GpuFrame::wait_for_capture`].)
#[derive(Clone, Debug)]
pub struct GpuHandles {
    /// The device the glass renders on; it must be a DX12 device.
    pub device: wgpu::Device,
}

impl GpuHandles {
    /// wgpu's `ID3D12Device`, as a new COM reference.
    fn d3d12_device(&self) -> Result<ID3D12Device> {
        // SAFETY: `as_hal` hands out the live hal device behind a guard; we only clone the COM
        // pointer out of it and do not keep the guard.
        let hal = unsafe { self.device.as_hal::<wgpu::hal::api::Dx12>() }.ok_or(
            BackdropError::Unsupported("the glass device is not a DX12 device"),
        )?;
        Ok(hal.raw_device().clone())
    }

    /// The adapter wgpu renders on: the capture device must be created on the same one.
    pub fn adapter_luid(&self) -> Result<LUID> {
        // SAFETY: `GetAdapterLuid` has no preconditions on a live device.
        Ok(unsafe { self.d3d12_device()?.GetAdapterLuid() })
    }
}

struct Slot {
    /// The writer's view of the shared memory. Kept alive for the life of the ring.
    d3d11: ID3D11Texture2D,
    /// The same memory in wgpu, `COPY_SRC` only.
    wgpu: wgpu::Texture,
}

/// What the writer (D3D11) side owns.
struct Writer {
    ctx: ID3D11DeviceContext4,
    fence_a: ID3D11Fence,
    fence_b: ID3D11Fence,
}

/// Counters of the ring.
#[derive(Debug, Default)]
struct RingCounters {
    written: AtomicU64,
    replaced: AtomicU64,
    dropped: AtomicU64,
    failed: AtomicU64,
}

/// What the ring counted so far.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RingStats {
    /// Frames written into a slot and published.
    pub written: u64,
    /// Unread frames replaced by a newer one (the glass was busy).
    pub replaced: u64,
    /// Frames dropped because every slot was in use.
    pub dropped: u64,
    /// Frames dropped because a D3D11 fence call failed.
    pub failed: u64,
}

/// Shared textures from the capture device into wgpu's D3D12 device, ordered by two shared fences.
///
/// ```text
///   WGC frame (D3D11, capture device)
///     |  CopySubresourceRegion(s) + edge fill          D3D11 immediate context, pool thread
///     v
///   slot k: D3D11 texture, SHARED | SHARED_NTHANDLE ----- NT handle ----> ID3D12Resource ---> wgpu::Texture
///     |  ID3D11DeviceContext4::Signal(fence A, n)                              (COPY_SRC only)
///     v                                                                          |
///   fence A (ID3D12Fence, SHARED, opened in D3D11 as ID3D11Fence)                |
///     '--- Queue::add_wait_fence(A, n): the D3D12 queue waits before the next submit's lists
///                                                                                v
///                                           copy_texture_to_texture(slot k -> glass backdrop texture)
///                                                                                |
///   fence B  <--- Queue::add_signal_fence(B, m): signalled after that submit's lists
///     '--- ID3D11DeviceContext4::Wait(B, m) before the writer reuses slot k
/// ```
///
/// Shared NT-handle textures and shared fences are the documented cross-API mechanism between
/// Direct3D 11 and 12. The wgpu 30 DX12 backend has the hooks this needs
/// (`Device::texture_from_raw` with `create_texture_from_hal`, and `Queue::add_wait_fence` /
/// `add_signal_fence`, which enqueue `ID3D12CommandQueue::Wait` before and `Signal` after the lists
/// of the next `queue.submit`, on the queue wgpu itself submits to). Four slots, not one: the writer
/// never touches a slot the glass is reading (fence B), and a newer frame replaces an unread one, so
/// the glass always gets the newest.
pub struct SharedRing {
    // Field order is drop order. The raw D3D12 fences must be released before `slots`: the slots'
    // wgpu textures can hold the last reference to wgpu's state, whose drop unloads `d3d12.dll`
    // (a fence released after that crashes, e.g. a ring dropped late by a cancelled start worker).
    /// Fence A on the D3D12 side: signalled by D3D11, waited by the glass queue.
    fence_a: ID3D12Fence,
    /// Fence B on the D3D12 side: signalled by the glass queue, waited by D3D11.
    fence_b: ID3D12Fence,
    /// The size of every slot.
    size: (u32, u32),
    slots: Vec<Slot>,
    state: Mutex<SlotTable>,
    writer: Writer,
    next_a: AtomicU64,
    next_b: AtomicU64,
    seq: AtomicU64,
    /// The region each slot's frame was captured for, set by the writer before it publishes.
    tags: Vec<Mutex<Region>>,
    counters: RingCounters,
}

/// A fence made on the D3D12 device and opened in D3D11.
fn shared_fence(d3d12: &ID3D12Device, d3d: &D3d) -> Result<(ID3D12Fence, ID3D11Fence)> {
    // SAFETY: plain COM calls; the NT handle is closed once both devices hold the fence.
    unsafe {
        let f12: ID3D12Fence = d3d12
            .CreateFence(0, D3D12_FENCE_FLAG_SHARED)
            .map_err(win32("CreateFence"))?;
        let handle = d3d12
            .CreateSharedHandle(&f12, None, GENERIC_ALL, PCWSTR::null())
            .map_err(win32("CreateSharedHandle(fence)"))?;
        let dev5: ID3D11Device5 = d3d.device.cast().map_err(win32("cast to ID3D11Device5"))?;
        let mut f11: Option<ID3D11Fence> = None;
        let opened = dev5.OpenSharedFence(handle, &mut f11);
        let _ = CloseHandle(handle);
        opened.map_err(win32("OpenSharedFence"))?;
        Ok((
            f12,
            f11.ok_or(BackdropError::Missing("OpenSharedFence returned no fence"))?,
        ))
    }
}

/// One shared texture: made in D3D11, opened in D3D12, wrapped for wgpu.
fn make_slot(
    handles: &GpuHandles,
    d3d12: &ID3D12Device,
    d3d: &D3d,
    (w, h): (u32, u32),
    index: usize,
) -> Result<Slot> {
    let desc = D3D11_TEXTURE2D_DESC {
        Width: w,
        Height: h,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
        CPUAccessFlags: 0,
        MiscFlags: (D3D11_RESOURCE_MISC_SHARED | D3D11_RESOURCE_MISC_SHARED_NTHANDLE).0 as u32,
    };
    let mut texture = None;
    // SAFETY: `desc` is a valid description and `texture` a valid out pointer.
    unsafe { d3d.device.CreateTexture2D(&desc, None, Some(&mut texture)) }
        .map_err(win32("CreateTexture2D(shared)"))?;
    let texture: ID3D11Texture2D = texture.ok_or(BackdropError::Missing(
        "CreateTexture2D returned no texture",
    ))?;

    let handle: HANDLE = {
        let resource: IDXGIResource1 = texture.cast().map_err(win32("cast to IDXGIResource1"))?;
        // SAFETY: no security attributes, no name: an anonymous handle valid in this process only.
        unsafe {
            resource.CreateSharedHandle(
                None,
                DXGI_SHARED_RESOURCE_READ.0 | DXGI_SHARED_RESOURCE_WRITE.0,
                PCWSTR::null(),
            )
        }
        .map_err(win32("CreateSharedHandle(texture)"))?
    };
    let mut opened: Option<ID3D12Resource> = None;
    // SAFETY: `handle` was just made from a live shared texture; it is closed right after.
    let result = unsafe { d3d12.OpenSharedHandle(handle, &mut opened) };
    // SAFETY: `handle` is ours and closed once.
    let _ = unsafe { CloseHandle(handle) };
    result.map_err(win32("OpenSharedHandle(texture)"))?;
    let resource = opened.ok_or(BackdropError::Missing(
        "OpenSharedHandle returned no resource",
    ))?;

    let size = wgpu::Extent3d {
        width: w,
        height: h,
        depth_or_array_layers: 1,
    };
    // SAFETY: `resource` is a live 2D BGRA8 texture of exactly `size`, one mip, one sample, on
    // the device behind `handles.device`. We declare it `COPY_SRC` and never use it any other way,
    // so wgpu never emits a state transition for memory it does not own: D3D12 promotes a shared
    // (simultaneous-access) texture from COMMON to COPY_SOURCE implicitly and decays it back when
    // the submit ends. The fences order the D3D11 writes against those reads.
    let wgpu_texture = unsafe {
        let hal = wgpu::hal::dx12::Device::texture_from_raw(
            resource,
            FORMAT,
            wgpu::TextureDimension::D2,
            size,
            1,
            1,
        );
        handles
            .device
            .create_texture_from_hal::<wgpu::hal::api::Dx12>(
                hal,
                &wgpu::TextureDescriptor {
                    label: Some(&format!("shared backdrop slot {index}")),
                    size,
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: FORMAT,
                    usage: wgpu::TextureUsages::COPY_SRC,
                    view_formats: &[],
                },
                wgpu::wgt::TextureUses::COPY_SRC,
            )
    };
    Ok(Slot {
        d3d11: texture,
        wgpu: wgpu_texture,
    })
}

impl SharedRing {
    /// Makes the ring on the capture device `d3d`, which must be on the glass's adapter
    /// ([`D3d::on_adapter`]). Every slot is `size` pixels.
    pub fn new(handles: &GpuHandles, d3d: &D3d, size: (u32, u32)) -> Result<Arc<Self>> {
        let d3d12 = handles.d3d12_device()?;
        let slots = (0..SLOTS)
            .map(|i| make_slot(handles, &d3d12, d3d, size, i))
            .collect::<Result<Vec<_>>>()?;
        let (a12, a11) = shared_fence(&d3d12, d3d)?;
        let (b12, b11) = shared_fence(&d3d12, d3d)?;
        let ctx: ID3D11DeviceContext4 = d3d.context.cast().map_err(win32(
            "cast to ID3D11DeviceContext4 (needs Windows 10 1703)",
        ))?;
        Ok(Arc::new(Self {
            size,
            slots,
            state: Mutex::new(SlotTable::new()),
            writer: Writer {
                ctx,
                fence_a: a11,
                fence_b: b11,
            },
            fence_a: a12,
            fence_b: b12,
            next_a: AtomicU64::new(0),
            next_b: AtomicU64::new(0),
            seq: AtomicU64::new(0),
            tags: (0..SLOTS)
                .map(|_| {
                    Mutex::new(Region {
                        x: 0,
                        y: 0,
                        w: size.0,
                        h: size.1,
                    })
                })
                .collect(),
            counters: RingCounters::default(),
        }))
    }

    /// The size of every slot: a ring is reused by a new capture session only when the region has this size.
    pub fn size(&self) -> (u32, u32) {
        self.size
    }

    /// A frame waits for [`take`](Self::take).
    pub fn has_pending(&self) -> bool {
        lock(&self.state).has_pending()
    }

    /// Starts the epoch of a new capture session that reuses the ring (after a suspension) and returns it: the unread
    /// frame is dropped (the new session must not show what was captured before it; the frame was never read, so its
    /// slot owes no fence) and [`write`](Self::write) refuses a writer of an older epoch, one whose handler was still
    /// running when its session was stopped.
    pub fn discard_pending(&self) -> u64 {
        let mut table = lock(&self.state);
        table.discard();
        table.epoch()
    }

    /// The epoch a writer made now belongs to (`write` takes it).
    pub fn epoch(&self) -> u64 {
        lock(&self.state).epoch()
    }

    /// The capture-device texture of `slot`, for the frame tap's read-back (tests only: the
    /// product never reads a slot on the CPU).
    pub(crate) fn slot_texture(&self, slot: usize) -> &ID3D11Texture2D {
        &self.slots[slot].d3d11
    }

    /// What the ring counted so far.
    pub fn stats(&self) -> RingStats {
        let c = &self.counters;
        RingStats {
            written: c.written.load(Ordering::Relaxed),
            replaced: c.replaced.load(Ordering::Relaxed),
            dropped: c.dropped.load(Ordering::Relaxed),
            failed: c.failed.load(Ordering::Relaxed),
        }
    }

    /// Writer (pool thread): copies `src`, the captured frame, into a slot by `ops` and publishes
    /// it as the newest frame. Returns the frame's sequence number and its slot, or `None` when
    /// the frame was dropped (no free slot, or a D3D11 call failed). `region` is what the frame
    /// was captured for; the glass reads it back from [`GpuFrame::region`]. `epoch` is the one the writer was made
    /// for ([`epoch`](Self::epoch), [`discard_pending`](Self::discard_pending)): a frame of an older epoch is dropped.
    pub fn write(
        &self,
        src: &ID3D11Texture2D,
        ops: &[CopyOp],
        time: i64,
        region: Region,
        epoch: u64,
    ) -> Option<(u64, usize)> {
        let Grant {
            slot,
            wait,
            replaced,
        } = {
            let mut table = lock(&self.state);
            let granted = if table.is_current(epoch) {
                table.acquire()
            } else {
                None
            };
            drop(table);
            let Some(grant) = granted else {
                self.counters.dropped.fetch_add(1, Ordering::Relaxed);
                return None;
            };
            grant
        };
        if replaced {
            self.counters.replaced.fetch_add(1, Ordering::Relaxed);
        }
        let w = &self.writer;
        let dst = &self.slots[slot].d3d11;
        let ready = self.next_a.fetch_add(1, Ordering::Relaxed) + 1;
        // SAFETY: both textures are live; boxes come from `plan_copies` and lie inside the `size`
        // of the slot and of the frame (the caller checked the frame's size). Copies from the slot
        // itself read a part already written by an earlier op of this same list, and never overlap
        // their destination.
        let ok = unsafe {
            // Do not overwrite what the glass queue may still be reading.
            let waited = wait == 0 || w.ctx.Wait(&w.fence_b, wait).is_ok();
            if waited {
                for op in ops {
                    let b = D3D11_BOX {
                        left: op.x0,
                        top: op.y0,
                        front: 0,
                        right: op.x1,
                        bottom: op.y1,
                        back: 1,
                    };
                    let from: &ID3D11Texture2D = match op.from {
                        CopySource::Frame => src,
                        CopySource::Slot => dst,
                    };
                    w.ctx
                        .CopySubresourceRegion(dst, 0, op.dx, op.dy, 0, from, 0, Some(&b));
                }
            }
            let signalled = waited && w.ctx.Signal(&w.fence_a, ready).is_ok();
            // Hand the commands to the GPU now, not at the next implicit flush.
            w.ctx.Flush();
            signalled
        };
        let mut table = lock(&self.state);
        if !ok {
            table.abandon(slot);
            self.counters.failed.fetch_add(1, Ordering::Relaxed);
            return None;
        }
        if !table.is_current(epoch) {
            // The session this frame belongs to ended while it was copied: not published.
            table.abandon(slot);
            return None;
        }
        let seq = self.seq.fetch_add(1, Ordering::Relaxed) + 1;
        *lock(&self.tags[slot]) = region;
        if table.publish(slot, ready, time, seq) {
            self.counters.replaced.fetch_add(1, Ordering::Relaxed);
        }
        self.counters.written.fetch_add(1, Ordering::Relaxed);
        Some((seq, slot))
    }

    /// Glass (UI thread): the newest frame not yet taken.
    pub fn take(self: &Arc<Self>) -> Option<GpuFrame> {
        let p = lock(&self.state).take()?;
        let region = *lock(&self.tags[p.slot]);
        Some(GpuFrame {
            ring: self.clone(),
            slot: p.slot,
            region,
            ready: p.ready,
            time: p.time,
            seq: p.seq,
            read_done: 0,
        })
    }

    fn release(&self, slot: usize, read_done: u64) {
        lock(&self.state).release(slot, read_done);
    }
}

/// A captured frame in GPU memory: one slot of the ring, owned by the glass until it is dropped.
///
/// Reading it is [`copy_to`](Self::copy_to), or: [`wait_for_capture`](Self::wait_for_capture), a copy from
/// [`texture`](Self::texture), [`done_reading`](Self::done_reading), then `queue.submit`. The slot
/// goes back to the writer when the frame is dropped, so drop it after the submit.
pub struct GpuFrame {
    ring: Arc<SharedRing>,
    slot: usize,
    ready: u64,
    /// The region the frame was captured for.
    pub region: Region,
    /// When the OS composed the frame, in `clock::qpc_100ns` units.
    pub time: i64,
    /// Counts the frames of the ring, from 1.
    pub seq: u64,
    read_done: u64,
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

#[cfg(test)]
mod tests {
    //! The ring against a real DX12 device: frames written on the capture device arrive whole in a wgpu texture through
    //! `copy_to`, and a slot owes the writer a wait on fence B only when the glass queue read it. Skipped when there is
    //! no DX12 adapter. No window and no desktop capture.

    use super::*;
    use crate::backdrop::share::slots::Phase;
    use windows::Win32::Graphics::Direct3D11::D3D11_SUBRESOURCE_DATA;

    const W: u32 = 64;
    const H: u32 = 32;

    /// Fields drop in order: the ring first, then the capture device, the glass device last.
    struct Rig {
        ring: Arc<SharedRing>,
        d3d: D3d,
        gpu: dbb_glass::Gpu,
    }

    fn rig() -> Option<Rig> {
        let Ok(gpu) = dbb_glass::Gpu::new(wgpu::Backends::DX12) else {
            eprintln!("no DX12 adapter: skipped");
            return None;
        };
        let handles = GpuHandles {
            device: gpu.device.clone(),
        };
        let d3d = D3d::on_adapter(handles.adapter_luid().expect("luid")).expect("capture device");
        let ring = SharedRing::new(&handles, &d3d, (W, H)).expect("ring");
        Some(Rig { ring, d3d, gpu })
    }

    /// Pixels that differ per position and per `seed`, BGRA, tightly packed.
    fn pattern(seed: u8) -> Vec<u8> {
        (0..W * H * 4)
            .map(|i| (i as u8).wrapping_mul(31).wrapping_add(seed))
            .collect()
    }

    impl Rig {
        /// A captured frame on the capture device, with `pixels`, written into the ring.
        fn write(&self, pixels: &[u8]) -> (u64, usize) {
            let desc = D3D11_TEXTURE2D_DESC {
                Width: W,
                Height: H,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
                ..Default::default()
            };
            let data = D3D11_SUBRESOURCE_DATA {
                pSysMem: pixels.as_ptr().cast(),
                SysMemPitch: W * 4,
                SysMemSlicePitch: 0,
            };
            let mut src = None;
            // SAFETY: `pixels` holds W * H * 4 bytes and outlives the call, which copies them.
            unsafe {
                self.d3d
                    .device
                    .CreateTexture2D(&desc, Some(&data), Some(&mut src))
            }
            .expect("source texture");
            let src = src.expect("source texture");
            let all = CopyOp {
                from: CopySource::Frame,
                x0: 0,
                y0: 0,
                x1: W,
                y1: H,
                dx: 0,
                dy: 0,
            };
            let region = Region {
                x: 0,
                y: 0,
                w: W,
                h: H,
            };
            self.ring
                .write(&src, &[all], 0, region, self.ring.epoch())
                .expect("a free slot")
        }

        /// What the glass does for a frame: the copy in its own command buffer, a draw in another, one submit.
        fn read_into(&self, frame: &mut GpuFrame, backdrop: &wgpu::Texture) {
            let device = &self.gpu.device;
            let mut copy = device.create_command_encoder(&Default::default());
            let extent = wgpu::Extent3d {
                width: W,
                height: H,
                depth_or_array_layers: 1,
            };
            frame
                .copy_to(&self.gpu.queue, &mut copy, backdrop.as_image_copy(), extent)
                .expect("copy_to");
            let target = self.gpu.target("test draw", 8, 8);
            let view = target.create_view(&Default::default());
            let mut draw = device.create_command_encoder(&Default::default());
            drop(draw.begin_render_pass(&wgpu::RenderPassDescriptor {
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::RED),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            }));
            self.gpu.queue.submit([copy.finish(), draw.finish()]);
        }

        /// The backdrop texture's pixels, read on the CPU.
        fn read_back(&self, backdrop: &wgpu::Texture) -> Vec<u8> {
            let device = &self.gpu.device;
            let row = W * 4;
            assert_eq!(
                row % wgpu::COPY_BYTES_PER_ROW_ALIGNMENT,
                0,
                "rows need no padding"
            );
            let buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("test readback"),
                size: u64::from(row * H),
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            let mut encoder = device.create_command_encoder(&Default::default());
            encoder.copy_texture_to_buffer(
                backdrop.as_image_copy(),
                wgpu::TexelCopyBufferInfo {
                    buffer: &buffer,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(row),
                        rows_per_image: Some(H),
                    },
                },
                wgpu::Extent3d {
                    width: W,
                    height: H,
                    depth_or_array_layers: 1,
                },
            );
            self.gpu.queue.submit([encoder.finish()]);
            buffer
                .slice(..)
                .map_async(wgpu::MapMode::Read, |r| r.expect("map"));
            self.gpu.wait();
            let bytes = buffer
                .slice(..)
                .get_mapped_range()
                .expect("mapped range")
                .to_vec();
            buffer.unmap();
            bytes
        }

        fn slot_state(&self, slot: usize) -> (Phase, u64) {
            let table = lock(&self.ring.state);
            (table.slots[slot].phase, table.slots[slot].read_done)
        }
    }

    #[test]
    fn a_frame_read_in_the_draw_submit_arrives_whole_even_when_the_slot_is_rewritten_at_once() {
        let Some(rig) = rig() else { return };
        let backdrop = rig.gpu.backdrop_texture("test backdrop", W, H, FORMAT);
        let (_, slot) = rig.write(&pattern(1));
        let mut frame = rig.ring.take().expect("the frame");
        assert_eq!(frame.slot, slot);
        rig.read_into(&mut frame, &backdrop);
        drop(frame);
        let (phase, owed) = rig.slot_state(slot);
        assert_eq!(phase, Phase::Free);
        assert!(
            owed > 0,
            "the slot was read: the writer owes a wait on fence B"
        );
        // The next frame lands in the slot the glass just released, with the GPU possibly still running the copy: the
        // writer's wait on fence B is what keeps the first frame whole.
        let (_, second) = rig.write(&pattern(2));
        assert_eq!(second, slot, "the first free slot is reused");
        assert_eq!(rig.slot_state(slot).1, 0, "the writer took the debt");
        assert_eq!(rig.read_back(&backdrop), pattern(1));
        assert_eq!(rig.gpu.error_count(), 0);
    }

    #[test]
    fn a_frame_replaced_before_the_draw_comes_back_unread() {
        let Some(rig) = rig() else { return };
        let backdrop = rig.gpu.backdrop_texture("test backdrop", W, H, FORMAT);
        // Two uploads before a present: the first frame is dropped without a read (the glass keeps the newest).
        let (_, first) = rig.write(&pattern(1));
        let unread = rig.ring.take().expect("the first frame");
        let (_, second) = rig.write(&pattern(2));
        let mut newest = rig.ring.take().expect("the second frame");
        assert_ne!(first, second);
        drop(unread);
        assert_eq!(
            rig.slot_state(first),
            (Phase::Free, 0),
            "nothing read it: no wait is owed"
        );
        rig.read_into(&mut newest, &backdrop);
        drop(newest);
        let (phase, owed) = rig.slot_state(second);
        assert_eq!(phase, Phase::Free);
        assert!(owed > 0);
        assert_eq!(rig.read_back(&backdrop), pattern(2));
        assert_eq!(rig.gpu.error_count(), 0);
    }
}

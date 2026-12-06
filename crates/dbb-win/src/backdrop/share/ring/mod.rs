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
            Direct3D12::{
                ID3D12Device, ID3D12Fence, ID3D12Resource, D3D12_FENCE_FLAG_NONE,
                D3D12_FENCE_FLAG_SHARED,
            },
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

mod frame;

pub use frame::GpuFrame;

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

/// What [`SharedRing::write`] did with a frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Written {
    /// The frame is the newest one, in `slot`, numbered `seq`.
    Slot { seq: u64, slot: usize },
    /// No slot was free for it (the glass holds one, the others wait for its reads): dropped and counted. A slot can be
    /// written once fence B has reached `until`, the lowest value the free slots wait for; `None` when no slot is free
    /// at all (only the glass's release frees one: nothing to wait on).
    NoSlot { until: Option<u64> },
    /// Refused or failed: a D3D11 call failed, or the epoch of the writer is over. Retrying cannot help.
    Lost,
}

/// Shared textures from the capture device into wgpu's D3D12 device, ordered by a shared fence (A) and a CPU-checked one (B).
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
///     '--- the writer reads B's completed value on the CPU and reuses slot k only once B >= m
/// ```
///
/// Shared NT-handle textures and shared fences are the documented cross-API mechanism between
/// Direct3D 11 and 12. The wgpu 30 DX12 backend has the hooks this needs
/// (`Device::texture_from_raw` with `create_texture_from_hal`, and `Queue::add_wait_fence` /
/// `add_signal_fence`, which enqueue `ID3D12CommandQueue::Wait` before and `Signal` after the lists
/// of the next `queue.submit`, on the queue wgpu itself submits to). Four slots, not one: the writer
/// never touches a slot the glass is reading (fence B), and a newer frame replaces an unread one, so
/// the glass always gets the newest.
///
/// The capture device never waits on the GPU for fence B (no `ID3D11DeviceContext4::Wait`): a wait queued on the
/// shared immediate context would stall every other ring's copies on that context behind the glass queue, and a value
/// that is never signalled (a read whose submit did not happen) would stall both queues for good. The writer looks at
/// the value fence B has reached and skips a slot whose read is still to run; with no slot left the frame is dropped
/// and counted. That lets every source share one capture device (`device_pool`). Fence B is not shared: only the
/// glass's queue signals it. The dropped frame is not lost for good: the feed keeps it and asks fence B for an event
/// ([`notify_slot_free`](SharedRing::notify_slot_free)) at the value the free slots wait for, so the newest frame of a
/// change reaches the glass once a slot frees, with no timer and no polling.
pub struct SharedRing {
    // Field order is drop order. The raw D3D12 fences must be released before `slots`: the slots'
    // wgpu textures can hold the last reference to wgpu's state, whose drop unloads `d3d12.dll`
    // (a fence released after that crashes, e.g. a ring dropped late by a cancelled start worker).
    /// Fence A on the D3D12 side: signalled by D3D11, waited by the glass queue.
    fence_a: ID3D12Fence,
    /// Fence B on the D3D12 side: signalled by the glass queue, read by the writer on the CPU.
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
    size: (u32, u32),
    index: usize,
) -> Result<Slot> {
    let texture = create_shared_texture(d3d, size)?;
    let resource = open_in_d3d12(d3d12, &texture)?;
    let wgpu_texture = wrap_for_wgpu(handles, resource, size, index);
    Ok(Slot {
        d3d11: texture,
        wgpu: wgpu_texture,
    })
}

/// The shared texture, made on the capture device.
fn create_shared_texture(d3d: &D3d, (w, h): (u32, u32)) -> Result<ID3D11Texture2D> {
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
    texture.ok_or(BackdropError::Missing(
        "CreateTexture2D returned no texture",
    ))
}

/// The same texture opened on the D3D12 device, through an NT handle.
fn open_in_d3d12(d3d12: &ID3D12Device, texture: &ID3D11Texture2D) -> Result<ID3D12Resource> {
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
    opened.ok_or(BackdropError::Missing(
        "OpenSharedHandle returned no resource",
    ))
}

/// The D3D12 resource wrapped as a wgpu texture on the glass's device.
fn wrap_for_wgpu(
    handles: &GpuHandles,
    resource: ID3D12Resource,
    (w, h): (u32, u32),
    index: usize,
) -> wgpu::Texture {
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
    unsafe {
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
    }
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
        // SAFETY: a plain call on a live device.
        let b12: ID3D12Fence =
            unsafe { d3d12.CreateFence(0, D3D12_FENCE_FLAG_NONE) }.map_err(win32("CreateFence"))?;
        let ctx: ID3D11DeviceContext4 = d3d.context.cast().map_err(win32(
            "cast to ID3D11DeviceContext4 (needs Windows 10 1703)",
        ))?;
        Ok(Arc::new(Self {
            size,
            slots,
            state: Mutex::new(SlotTable::new()),
            writer: Writer { ctx, fence_a: a11 },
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

    /// Writer (pool thread): copies `src`, the captured frame, into a slot by `ops` and publishes it as the newest
    /// frame ([`Written::Slot`]: its sequence number and slot). The frame is dropped when no slot has its last read done
    /// ([`Written::NoSlot`]: the caller may keep it and write it again, see [`notify_slot_free`](Self::notify_slot_free))
    /// or when a D3D11 call failed or the epoch is not current ([`Written::Lost`]); it never waits for the GPU. `region`
    /// is what the frame was captured for; the glass reads it back from [`GpuFrame::region`]. `epoch` is the one the
    /// writer was made for ([`epoch`](Self::epoch), [`discard_pending`](Self::discard_pending)): a frame of an older
    /// epoch is dropped.
    pub fn write(
        &self,
        src: &ID3D11Texture2D,
        ops: &[CopyOp],
        time: i64,
        region: Region,
        epoch: u64,
    ) -> Written {
        let Grant { slot, replaced } = match self.grant(epoch) {
            Ok(grant) => grant,
            Err(refused) => return refused,
        };
        if replaced {
            self.counters.replaced.fetch_add(1, Ordering::Relaxed);
        }
        let ready = self.next_a.fetch_add(1, Ordering::Relaxed) + 1;
        let ok = self.copy_into_slot(slot, ready, src, ops);
        let mut table = lock(&self.state);
        if !ok {
            table.abandon(slot);
            self.counters.failed.fetch_add(1, Ordering::Relaxed);
            return Written::Lost;
        }
        if !table.is_current(epoch) {
            // The session this frame belongs to ended while it was copied: not published.
            table.abandon(slot);
            return Written::Lost;
        }
        let seq = self.seq.fetch_add(1, Ordering::Relaxed) + 1;
        *lock(&self.tags[slot]) = region;
        if table.publish(slot, ready, time, seq) {
            self.counters.replaced.fetch_add(1, Ordering::Relaxed);
        }
        self.counters.written.fetch_add(1, Ordering::Relaxed);
        Written::Slot { seq, slot }
    }

    /// Asks fence B to signal `event` once it has reached `value` (at once when it has): what a writer that was refused
    /// for lack of a slot ([`Written::NoSlot`]) waits for. `false` when the fence refuses.
    pub fn notify_slot_free(&self, value: u64, event: HANDLE) -> bool {
        // SAFETY: a plain call on a live fence; `event` is a live event handle.
        unsafe { self.fence_b.SetEventOnCompletion(value, event) }.is_ok()
    }

    /// A slot for a frame of `epoch`; the frame is counted as dropped when there is none.
    fn grant(&self, epoch: u64) -> std::result::Result<Grant, Written> {
        let completed = self.completed_b();
        let mut table = lock(&self.state);
        let refused = if table.is_current(epoch) {
            match table.acquire(completed) {
                Some(grant) => return Ok(grant),
                None => Written::NoSlot {
                    until: table.next_free_at(),
                },
            }
        } else {
            Written::Lost
        };
        drop(table);
        self.counters.dropped.fetch_add(1, Ordering::Relaxed);
        Err(refused)
    }

    /// The value the glass queue has signalled on fence B so far: every read submitted up to it has run. Read before
    /// the table's lock; the value only grows, so an older one only makes a slot look busy for longer.
    pub fn completed_b(&self) -> u64 {
        // SAFETY: a plain call on a live fence.
        unsafe { self.fence_b.GetCompletedValue() }
    }

    /// Copies `src` into `slot` by `ops` and signals fence A with `ready`. False when a D3D11 call failed.
    fn copy_into_slot(
        &self,
        slot: usize,
        ready: u64,
        src: &ID3D11Texture2D,
        ops: &[CopyOp],
    ) -> bool {
        let w = &self.writer;
        let dst = &self.slots[slot].d3d11;
        // SAFETY: both textures are live; boxes come from `plan_copies` and lie inside the `size`
        // of the slot and of the frame (the caller checked the frame's size). Copies from the slot
        // itself read a part already written by an earlier op of this same list, and never overlap
        // their destination.
        unsafe {
            // The slot is free and fence B has reached its last read (`grant`): nothing the glass reads is overwritten.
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
            let signalled = w.ctx.Signal(&w.fence_a, ready).is_ok();
            // Hand the commands to the GPU now, not at the next implicit flush.
            w.ctx.Flush();
            signalled
        }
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

#[cfg(test)]
mod tests;

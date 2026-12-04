//! LB4: the GPU-only path from the capture session's D3D11 device into wgpu's D3D12 device.
//!
//! Windows.Graphics.Capture hands frames over as D3D11 textures on a device WE create; the glass
//! renders on wgpu's DX12 device. LB2 crossed between them through the CPU (staging texture,
//! `Map`, `write_texture`). This module crosses on the GPU:
//!
//! ```text
//!   WGC frame (D3D11, capture device)
//!     |  CopySubresourceRegion(s) + edge fill          D3D11 immediate context, pool thread
//!     v
//!   slot k: D3D11 texture, SHARED | SHARED_NTHANDLE ----- NT handle ----> ID3D12Resource ---> wgpu::Texture
//!     |  ID3D11DeviceContext4::Signal(fence A, n)                              (COPY_SRC only)
//!     v                                                                          |
//!   fence A (ID3D12Fence, SHARED, opened in D3D11 as ID3D11Fence)                |
//!     '--- Queue::add_wait_fence(A, n): the D3D12 queue waits before the next submit's lists
//!                                                                                v
//!                                           copy_texture_to_texture(slot k -> glass backdrop texture)
//!                                                                                |
//!   fence B  <--- Queue::add_signal_fence(B, m): signalled after that submit's lists
//!     '--- ID3D11DeviceContext4::Wait(B, m) before the writer reuses slot k
//! ```
//!
//! Why this and not the alternatives (see the README, "LB4 results"):
//!
//! * Shared NT-handle textures and shared fences are the documented cross-API mechanism between
//!   Direct3D 11 and 12 (`D3D11_RESOURCE_MISC_SHARED_NTHANDLE`, `IDXGIResource1::CreateSharedHandle`,
//!   `ID3D12Device::OpenSharedHandle`, `ID3D12Device::CreateFence(D3D12_FENCE_FLAG_SHARED)` +
//!   `CreateSharedHandle` + `ID3D11Device5::OpenSharedFence`, `ID3D11DeviceContext4::Signal/Wait`).
//!   The wgpu 30 DX12 backend has exactly the hooks this needs: `Device::texture_from_raw`
//!   with `wgpu::Device::create_texture_from_hal`, and `Queue::add_wait_fence` /
//!   `add_signal_fence`, which enqueue `ID3D12CommandQueue::Wait` before and `Signal` after the
//!   lists of the next `queue.submit`, on the queue wgpu itself submits to.
//! * D3D11On12 (a WGC pool on a device layered over wgpu's D3D12 queue) would need no fence, but it
//!   makes the capture runtime allocate its surfaces through the 11on12 layer (not a documented
//!   WGC configuration), puts every WGC copy on wgpu's queue from a pool thread, and couples wgpu's
//!   resource state tracking to 11on12's acquire / release states.
//! * Four slots, not one shared texture: the writer never touches a slot the glass is reading
//!   (fence B), and a newer frame replaces an unread one, so the glass always gets the newest.
//!
//! The only `unsafe` here is COM calls and the hal wrapping, each with a SAFETY comment.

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
                ID3D11Device5, ID3D11DeviceContext4, ID3D11Fence, ID3D11Texture2D, D3D11_BIND_SHADER_RESOURCE,
                D3D11_BOX, D3D11_RESOURCE_MISC_SHARED, D3D11_RESOURCE_MISC_SHARED_NTHANDLE,
                D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT,
            },
            Direct3D12::{ID3D12Device, ID3D12Fence, ID3D12Resource, D3D12_FENCE_FLAG_SHARED},
            Dxgi::{
                Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC},
                IDXGIResource1, DXGI_SHARED_RESOURCE_READ, DXGI_SHARED_RESOURCE_WRITE,
            },
        },
    },
};

use crate::sys::capture::{lock, D3d};

/// Textures in the ring: one being written, one waiting for the glass, one being read, one spare.
pub const SLOTS: usize = 4;

/// The BGRA format of captures; the glass's backdrop texture has the same one.
pub const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Bgra8Unorm;

/// `GENERIC_ALL`, the access mask of a shared fence handle.
const GENERIC_ALL: u32 = 0x1000_0000;

// ---------------------------------------------------------------------------------------
// What the glass hands to a source
// ---------------------------------------------------------------------------------------

/// The glass's wgpu device: what a source needs to import textures into it. (The glass orders the
/// reads itself, through its own queue: [`GpuFrame::wait_for_capture`].)
#[derive(Clone, Debug)]
pub struct GpuHandles {
    pub device: wgpu::Device,
}

impl GpuHandles {
    /// wgpu's `ID3D12Device`, as a new COM reference.
    fn d3d12_device(&self) -> Result<ID3D12Device, String> {
        // SAFETY: `as_hal` hands out the live hal device behind a guard; we only clone the COM
        // pointer out of it and do not keep the guard.
        let hal = unsafe { self.device.as_hal::<wgpu::hal::api::Dx12>() }
            .ok_or("the glass device is not a DX12 device")?;
        Ok(hal.raw_device().clone())
    }

    /// The adapter wgpu renders on: the capture device must be created on the same one.
    pub fn adapter_luid(&self) -> Result<LUID, String> {
        // SAFETY: `GetAdapterLuid` has no preconditions on a live device.
        Ok(unsafe { self.d3d12_device()?.GetAdapterLuid() })
    }
}

// ---------------------------------------------------------------------------------------
// Copy plan: the part of a frame that is on the monitor, and the repeated edge around it
// ---------------------------------------------------------------------------------------

/// Where a copy reads from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CopySource {
    /// The captured frame (same size and origin as the slot).
    Frame,
    /// The slot itself, in a part that is already filled.
    Slot,
}

/// One `CopySubresourceRegion`: the box `(x0, y0)..(x1, y1)` of `from` goes to `(dx, dy)` of the slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CopyOp {
    pub from: CopySource,
    pub x0: u32,
    pub y0: u32,
    pub x1: u32,
    pub y1: u32,
    pub dx: u32,
    pub dy: u32,
}

/// The copies that turn a `w` x `h` frame into the slot content the CPU path produced: the
/// `valid` rectangle (`x0, y0, x1, y1`, the part of the region that is on the monitor) copied as
/// it is, everything outside it filled by repeating the nearest valid pixel
/// (`analysis::fill_off_monitor`). The repeat uses doubling copies (1 pixel, then 1, 2, 4 ...),
/// so a 20 px margin is 5 small copies, not 20.
pub fn plan_copies(w: u32, h: u32, valid: (u32, u32, u32, u32)) -> Vec<CopyOp> {
    let (x0, y0, x1, y1) = valid;
    if x1 <= x0 || y1 <= y0 || x1 > w || y1 > h {
        return Vec::new();
    }
    let op = |from, a: (u32, u32), b: (u32, u32), d: (u32, u32)| CopyOp {
        from,
        x0: a.0,
        y0: a.1,
        x1: b.0,
        y1: b.1,
        dx: d.0,
        dy: d.1,
    };
    let mut ops = vec![op(CopySource::Frame, (x0, y0), (x1, y1), (x0, y0))];
    // Left of the valid part, rows y0..y1.
    if x0 > 0 {
        ops.push(op(CopySource::Frame, (x0, y0), (x0 + 1, y1), (x0 - 1, y0)));
        let mut filled = 1;
        while filled < x0 {
            let n = filled.min(x0 - filled);
            ops.push(op(
                CopySource::Slot,
                (x0 - filled, y0),
                (x0 - filled + n, y1),
                (x0 - filled - n, y0),
            ));
            filled += n;
        }
    }
    // Right of it.
    if x1 < w {
        ops.push(op(CopySource::Frame, (x1 - 1, y0), (x1, y1), (x1, y0)));
        let mut filled = 1;
        while x1 + filled < w {
            let n = filled.min(w - x1 - filled);
            ops.push(op(CopySource::Slot, (x1, y0), (x1 + n, y1), (x1 + filled, y0)));
            filled += n;
        }
    }
    // Above and below, over the full width (the sides are filled by now).
    if y0 > 0 {
        ops.push(op(CopySource::Slot, (0, y0), (w, y0 + 1), (0, y0 - 1)));
        let mut filled = 1;
        while filled < y0 {
            let n = filled.min(y0 - filled);
            ops.push(op(
                CopySource::Slot,
                (0, y0 - filled),
                (w, y0 - filled + n),
                (0, y0 - filled - n),
            ));
            filled += n;
        }
    }
    if y1 < h {
        ops.push(op(CopySource::Slot, (0, y1 - 1), (w, y1), (0, y1)));
        let mut filled = 1;
        while y1 + filled < h {
            let n = filled.min(h - y1 - filled);
            ops.push(op(CopySource::Slot, (0, y1), (w, y1 + n), (0, y1 + filled)));
            filled += n;
        }
    }
    ops
}

// ---------------------------------------------------------------------------------------
// The ring
// ---------------------------------------------------------------------------------------

struct Slot {
    /// The writer's view of the shared memory. Kept alive for the life of the ring.
    d3d11: ID3D11Texture2D,
    /// The same memory in wgpu, `COPY_SRC` only.
    wgpu: wgpu::Texture,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    /// Nobody uses it; the writer may take it after waiting for `read_done` on fence B.
    Free,
    /// Holds the newest frame, not yet taken by the glass.
    Pending,
    /// The glass has taken it and is (about to be) reading it.
    Held,
}

#[derive(Clone, Copy)]
struct SlotState {
    phase: Phase,
    /// Fence B value the writer must wait for before it writes again (0: nothing to wait for).
    read_done: u64,
}

struct Pending {
    slot: usize,
    /// Fence A value that is signalled when the copy into the slot is done.
    ready: u64,
    time: i64,
    seq: u64,
}

/// The bookkeeping of the ring: which slot is free, which holds the newest unread frame, which the
/// glass is reading. No GPU objects, so it is unit-tested. One writer (the capture pool thread) and
/// one reader (the UI thread) use it under the ring's mutex.
struct SlotTable {
    slots: [SlotState; SLOTS],
    pending: Option<Pending>,
}

/// What the writer gets for its next frame.
struct Grant {
    slot: usize,
    /// Fence B value to wait for before writing (0: none).
    wait: u64,
    /// An unread frame was given up to make room.
    replaced: bool,
}

impl SlotTable {
    fn new() -> Self {
        Self {
            slots: [SlotState {
                phase: Phase::Free,
                read_done: 0,
            }; SLOTS],
            pending: None,
        }
    }

    /// The slot the writer may fill: a free one, else the one holding an unread frame (the newer
    /// frame replaces it). `None` only when the glass holds every slot.
    fn acquire(&mut self) -> Option<Grant> {
        let (slot, replaced) = match self.slots.iter().position(|s| s.phase == Phase::Free) {
            Some(free) => (free, false),
            None => (self.pending.take()?.slot, true),
        };
        // The writer waits for that value itself, so it is not owed any more. The slot stays
        // `Free` while the (only) writer fills it: nothing else looks at a `Free` slot.
        let wait = std::mem::take(&mut self.slots[slot].read_done);
        Some(Grant {
            slot,
            wait,
            replaced,
        })
    }

    /// The writer finished `slot`: it is the newest frame now. True when it replaced an unread one
    /// (whose slot is free again; nothing owes it a wait, the glass queue never read it).
    fn publish(&mut self, slot: usize, ready: u64, time: i64, seq: u64) -> bool {
        self.slots[slot].phase = Phase::Pending;
        let newer = Pending {
            slot,
            ready,
            time,
            seq,
        };
        match self.pending.replace(newer) {
            Some(old) => {
                self.slots[old.slot] = SlotState {
                    phase: Phase::Free,
                    read_done: 0,
                };
                true
            }
            None => false,
        }
    }

    /// The writer could not finish `slot`: it is free again.
    fn abandon(&mut self, slot: usize) {
        self.slots[slot].phase = Phase::Free;
    }

    /// The reader takes the newest frame.
    fn take(&mut self) -> Option<Pending> {
        let p = self.pending.take()?;
        self.slots[p.slot].phase = Phase::Held;
        Some(p)
    }

    /// The reader is done with `slot`; the writer must wait for `read_done` on fence B before it
    /// writes there (0: the slot was never read).
    fn release(&mut self, slot: usize, read_done: u64) {
        self.slots[slot] = SlotState {
            phase: Phase::Free,
            read_done,
        };
    }
}

/// What the writer (D3D11) side owns.
struct Writer {
    ctx: ID3D11DeviceContext4,
    fence_a: ID3D11Fence,
    fence_b: ID3D11Fence,
}

/// Counters, printed when the source stops.
#[derive(Debug, Default)]
pub struct RingStats {
    /// Frames written into a slot and published.
    pub written: AtomicU64,
    /// Unread frames replaced by a newer one (the glass was busy).
    pub replaced: AtomicU64,
    /// Frames dropped because every slot was in use.
    pub dropped: AtomicU64,
    /// Frames dropped because a D3D11 fence call failed.
    pub failed: AtomicU64,
}

pub struct SharedRing {
    slots: Vec<Slot>,
    state: Mutex<SlotTable>,
    writer: Writer,
    /// Fence A on the D3D12 side: signalled by D3D11, waited by the glass queue.
    fence_a: ID3D12Fence,
    /// Fence B on the D3D12 side: signalled by the glass queue, waited by D3D11.
    fence_b: ID3D12Fence,
    next_a: AtomicU64,
    next_b: AtomicU64,
    seq: AtomicU64,
    pub stats: RingStats,
}

fn com(what: &'static str) -> impl FnOnce(windows::core::Error) -> String {
    move |e| format!("{what}: {e}")
}

/// A fence made on the D3D12 device and opened in D3D11.
fn shared_fence(d3d12: &ID3D12Device, d3d: &D3d) -> Result<(ID3D12Fence, ID3D11Fence), String> {
    // SAFETY: plain COM calls; the NT handle is closed once both devices hold the fence.
    unsafe {
        let f12: ID3D12Fence = d3d12
            .CreateFence(0, D3D12_FENCE_FLAG_SHARED)
            .map_err(com("CreateFence"))?;
        let handle = d3d12
            .CreateSharedHandle(&f12, None, GENERIC_ALL, PCWSTR::null())
            .map_err(com("CreateSharedHandle(fence)"))?;
        let dev5: ID3D11Device5 = d3d.device.cast().map_err(com("cast to ID3D11Device5"))?;
        let mut f11: Option<ID3D11Fence> = None;
        let opened = dev5.OpenSharedFence(handle, &mut f11);
        let _ = CloseHandle(handle);
        opened.map_err(com("OpenSharedFence"))?;
        Ok((f12, f11.ok_or("OpenSharedFence returned no fence")?))
    }
}

/// One shared texture: made in D3D11, opened in D3D12, wrapped for wgpu.
fn make_slot(
    handles: &GpuHandles,
    d3d12: &ID3D12Device,
    d3d: &D3d,
    (w, h): (u32, u32),
    index: usize,
) -> Result<Slot, String> {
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
        .map_err(com("CreateTexture2D(shared)"))?;
    let texture: ID3D11Texture2D = texture.ok_or("CreateTexture2D returned no texture")?;

    let handle: HANDLE = {
        let resource: IDXGIResource1 = texture.cast().map_err(com("cast to IDXGIResource1"))?;
        // SAFETY: no security attributes, no name: an anonymous handle valid in this process only.
        unsafe {
            resource.CreateSharedHandle(
                None,
                DXGI_SHARED_RESOURCE_READ.0 | DXGI_SHARED_RESOURCE_WRITE.0,
                PCWSTR::null(),
            )
        }
        .map_err(com("CreateSharedHandle(texture)"))?
    };
    let mut opened: Option<ID3D12Resource> = None;
    // SAFETY: `handle` was just made from a live shared texture; it is closed right after.
    let result = unsafe { d3d12.OpenSharedHandle(handle, &mut opened) };
    let _ = unsafe { CloseHandle(handle) };
    result.map_err(com("OpenSharedHandle(texture)"))?;
    let resource = opened.ok_or("OpenSharedHandle returned no resource")?;

    let size = wgpu::Extent3d {
        width: w,
        height: h,
        depth_or_array_layers: 1,
    };
    // SAFETY: `resource` is a live 2D BGRA8 texture of exactly `size`, one mip, one sample, on
    // the device behind `handles.device`. We declare it `COPY_SRC` and never use it any other way,
    // so wgpu never emits a state transition for memory it does not own: D3D12 promotes a shared
    // (simultaneous-access) texture from COMMON to COPY_SOURCE implicitly and decays it back when the
    // submit ends. The fences order the D3D11 writes against those reads.
    let wgpu_texture = unsafe {
        let hal = wgpu::hal::dx12::Device::texture_from_raw(
            resource,
            FORMAT,
            wgpu::TextureDimension::D2,
            size,
            1,
            1,
        );
        handles.device.create_texture_from_hal::<wgpu::hal::api::Dx12>(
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
    /// ([`D3d::on_adapter`]).
    pub fn new(handles: &GpuHandles, d3d: &D3d, size: (u32, u32)) -> Result<Arc<Self>, String> {
        let d3d12 = handles.d3d12_device()?;
        let slots = (0..SLOTS)
            .map(|i| make_slot(handles, &d3d12, d3d, size, i))
            .collect::<Result<Vec<_>, _>>()?;
        let (a12, a11) = shared_fence(&d3d12, d3d)?;
        let (b12, b11) = shared_fence(&d3d12, d3d)?;
        let ctx: ID3D11DeviceContext4 = d3d
            .context
            .cast()
            .map_err(com("cast to ID3D11DeviceContext4 (needs Windows 10 1703)"))?;
        Ok(Arc::new(Self {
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
            stats: RingStats::default(),
        }))
    }

    /// Writer (pool thread): copies `src`, the captured frame, into a slot by `ops` and
    /// publishes it as the newest frame. Returns the frame's sequence number and its slot, or
    /// `None` when the frame was dropped (no free slot, or a D3D11 call failed).
    pub fn write(&self, src: &ID3D11Texture2D, ops: &[CopyOp], time: i64) -> Option<(u64, usize)> {
        let Grant {
            slot,
            wait,
            replaced,
        } = {
            let granted = lock(&self.state).acquire();
            let Some(grant) = granted else {
                self.stats.dropped.fetch_add(1, Ordering::Relaxed);
                return None;
            };
            grant
        };
        if replaced {
            self.stats.replaced.fetch_add(1, Ordering::Relaxed);
        }
        let w = &self.writer;
        let dst = &self.slots[slot].d3d11;
        let ready = self.next_a.fetch_add(1, Ordering::Relaxed) + 1;
        // SAFETY: both textures are live; boxes come from `plan_copies` and lie inside the
        // `size` of the slot and of the frame (the caller checked the frame's size). Copies from
        // the slot itself read a part already written by an earlier op of this same list, and
        // never overlap their destination.
        let ok = unsafe {
            // Do not overwrite what the glass queue may still be reading.
            let waited = wait == 0
                || w.ctx.Wait(&w.fence_b, wait).map_err(|e| self.note_failure("Wait", e)).is_ok();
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
            let signalled = waited
                && w.ctx.Signal(&w.fence_a, ready).map_err(|e| self.note_failure("Signal", e)).is_ok();
            // Hand the commands to the GPU now, not at the next implicit flush.
            w.ctx.Flush();
            signalled
        };
        let mut table = lock(&self.state);
        if !ok {
            table.abandon(slot);
            self.stats.failed.fetch_add(1, Ordering::Relaxed);
            return None;
        }
        let seq = self.seq.fetch_add(1, Ordering::Relaxed) + 1;
        if table.publish(slot, ready, time, seq) {
            self.stats.replaced.fetch_add(1, Ordering::Relaxed);
        }
        self.stats.written.fetch_add(1, Ordering::Relaxed);
        Some((seq, slot))
    }

    /// Logs the first few failures of a D3D11 fence call.
    fn note_failure(&self, what: &str, e: windows::core::Error) {
        if self.stats.failed.load(Ordering::Relaxed) < 3 {
            println!("GPU ring: ID3D11DeviceContext4::{what} failed: {e}");
        }
    }

    /// Glass (UI thread): the newest frame not yet taken.
    pub fn take(self: &Arc<Self>) -> Option<GpuFrame> {
        let p = lock(&self.state).take()?;
        Some(GpuFrame {
            ring: self.clone(),
            slot: p.slot,
            ready: p.ready,
            time: p.time,
            seq: p.seq,
            read_done: 0,
        })
    }

    /// The D3D11 view of a slot, for the test readback: the memory the glass copies from.
    pub fn slot_texture(&self, slot: usize) -> ID3D11Texture2D {
        self.slots[slot].d3d11.clone()
    }

    fn release(&self, slot: usize, read_done: u64) {
        lock(&self.state).release(slot, read_done);
    }
}

/// A captured frame in GPU memory: one slot of the ring, owned by the glass until it is dropped.
/// Reading it is `wait_for_capture`, a copy that uses [`texture`](Self::texture), `done_reading`,
/// then `queue.submit`; the slot goes back to the writer when the frame is dropped.
pub struct GpuFrame {
    ring: Arc<SharedRing>,
    slot: usize,
    ready: u64,
    pub time: i64,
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
    pub fn texture(&self) -> &wgpu::Texture {
        &self.ring.slots[self.slot].wgpu
    }

    /// Makes the next `queue.submit` wait, on the GPU, until the capture device has finished writing
    /// this frame.
    pub fn wait_for_capture(&self, queue: &wgpu::Queue) -> Result<(), String> {
        // SAFETY: the hal queue is only used to stage a fence wait; the guard is dropped at once.
        let hal = unsafe { queue.as_hal::<wgpu::hal::api::Dx12>() }
            .ok_or("the glass queue is not a DX12 queue")?;
        hal.add_wait_fence(self.ring.fence_a.clone(), self.ready);
        Ok(())
    }

    /// Makes the next `queue.submit` signal fence B once its commands have run, and remembers the
    /// value: the writer waits for it before it reuses the slot. Call it after recording the last
    /// read of the slot, before submitting, and submit before dropping the frame.
    pub fn done_reading(&mut self, queue: &wgpu::Queue) -> Result<(), String> {
        // SAFETY: as in `wait_for_capture`.
        let hal = unsafe { queue.as_hal::<wgpu::hal::api::Dx12>() }
            .ok_or("the glass queue is not a DX12 queue")?;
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
    use super::*;
    use crate::selftest::analysis::fill_off_monitor;

    /// Applies a copy plan to a CPU image the way the D3D11 context would.
    fn apply(ops: &[CopyOp], frame: &[u8], w: u32, h: u32) -> Vec<u8> {
        let mut slot = vec![0xEEu8; (w * h * 4) as usize];
        for op in ops {
            let mut rows: Vec<Vec<u8>> = Vec::new();
            for y in op.y0..op.y1 {
                let src: &[u8] = match op.from {
                    CopySource::Frame => frame,
                    CopySource::Slot => &slot,
                };
                let start = ((y * w + op.x0) * 4) as usize;
                rows.push(src[start..start + ((op.x1 - op.x0) * 4) as usize].to_vec());
            }
            for (i, row) in rows.iter().enumerate() {
                let start = (((op.dy + i as u32) * w + op.dx) * 4) as usize;
                slot[start..start + row.len()].copy_from_slice(row);
            }
        }
        slot
    }

    fn image(w: u32, h: u32) -> Vec<u8> {
        (0..w * h)
            .flat_map(|i| {
                let (x, y) = (i % w, i / w);
                [x as u8, y as u8, (x * 7 + y * 13) as u8, 255]
            })
            .collect()
    }

    #[test]
    fn the_plan_gives_what_the_cpu_edge_fill_gives() {
        let (w, h) = (37u32, 23u32);
        let frame = image(w, h);
        // Fully on the monitor, sticking out on every side, left and right only, top only,
        // bottom only, one pixel margins and big margins.
        for valid in [
            (0, 0, w, h),
            (10, 7, 30, 15),
            (1, 1, w - 1, h - 1),
            (0, 4, w, h),
            (5, 0, w, h),
            (0, 0, w, 3),
            (20, 12, 21, 13),
            (9, 0, 28, h),
        ] {
            let ops = plan_copies(w, h, valid);
            let got = apply(&ops, &frame, w, h);
            let mut want = frame.clone();
            fill_off_monitor(&mut want, w, h, valid);
            assert_eq!(got, want, "valid {valid:?}, {} ops", ops.len());
        }
    }

    #[test]
    fn doubling_keeps_the_copy_count_logarithmic() {
        // A top-bar-like region: margins of 10 px left, right and above, nothing below.
        let ops = plan_copies(2580, 57, (10, 10, 2570, 57));
        // A 10 px margin is 1 + 1 + 2 + 4 + 2 pixels: 5 copies a side. main + 3 x 5 = 16.
        assert_eq!(ops.len(), 16);
        // 59 px margins (the widest top bar at 200 %) are 7 copies a side, not 59.
        let ops = plan_copies(2696, 210, (59, 59, 2637, 210));
        assert_eq!(ops.len(), 1 + 3 * 7);
    }

    /// Writes a frame the way `SharedRing::write` does against the table.
    fn write(t: &mut SlotTable, seq: u64) -> Option<usize> {
        let g = t.acquire()?;
        t.publish(g.slot, seq, 0, seq);
        Some(g.slot)
    }

    #[test]
    fn a_fast_writer_with_no_reader_never_runs_out_of_slots() {
        // The leak LB4 found: a frame replaced before the glass took it kept its slot forever, and
        // after four frames the writer dropped everything.
        let mut t = SlotTable::new();
        for seq in 1..=1000 {
            assert!(write(&mut t, seq).is_some(), "frame {seq} found no slot");
        }
        assert_eq!(t.take().map(|p| p.seq), Some(1000), "the newest frame wins");
        assert!(t.take().is_none());
    }

    #[test]
    fn a_publish_over_an_unread_frame_frees_its_slot() {
        let mut t = SlotTable::new();
        let a = write(&mut t, 1).unwrap();
        let g = t.acquire().unwrap();
        assert_ne!(g.slot, a);
        assert!(!g.replaced);
        assert!(t.publish(g.slot, 2, 0, 2), "the second frame replaced the first");
        let free = t.slots.iter().filter(|s| s.phase == Phase::Free).count();
        assert_eq!(free, SLOTS - 1, "only the newest frame holds a slot");
    }

    #[test]
    fn the_reader_keeps_a_slot_until_it_releases_it_and_the_writer_then_waits() {
        let mut t = SlotTable::new();
        write(&mut t, 1).unwrap();
        let held = t.take().unwrap();
        // The glass holds one slot; the writer can still write SLOTS - 1 frames, then replaces.
        for seq in 2..=50 {
            let slot = write(&mut t, seq).unwrap();
            assert_ne!(slot, held.slot, "the writer took the slot the glass is reading");
        }
        // Released after a submit that signalled fence B at 7: whoever writes there waits for 7.
        t.release(held.slot, 7);
        t.take();
        let mut waits = Vec::new();
        while let Some(g) = t.acquire() {
            waits.push((g.slot, g.wait));
            t.publish(g.slot, 0, 0, 0);
            t.take();
            if waits.len() == SLOTS {
                break;
            }
        }
        assert!(waits.contains(&(held.slot, 7)), "{waits:?}");
        assert_eq!(waits.iter().filter(|w| w.1 == 7).count(), 1, "the wait is owed once");
    }

    #[test]
    fn with_every_slot_held_the_frame_is_dropped() {
        let mut t = SlotTable::new();
        for seq in 1..=SLOTS as u64 {
            write(&mut t, seq).unwrap();
            t.take().unwrap();
        }
        assert!(t.acquire().is_none());
        t.release(0, 0);
        assert!(t.acquire().is_some());
    }

    #[test]
    fn an_abandoned_slot_is_free_again() {
        let mut t = SlotTable::new();
        let g = t.acquire().unwrap();
        t.abandon(g.slot);
        assert_eq!(t.acquire().unwrap().slot, g.slot);
    }

    #[test]
    fn nothing_valid_means_nothing_to_copy() {
        assert!(plan_copies(100, 50, (0, 0, 0, 0)).is_empty());
        assert!(plan_copies(100, 50, (10, 10, 5, 20)).is_empty());
        assert!(plan_copies(100, 50, (0, 0, 101, 50)).is_empty());
    }

    #[test]
    fn copies_never_overlap_their_own_source() {
        let ops = plan_copies(200, 60, (13, 9, 170, 41));
        for op in ops.iter().filter(|o| o.from == CopySource::Slot) {
            let (w, h) = (op.x1 - op.x0, op.y1 - op.y0);
            let disjoint = op.dx + w <= op.x0 || op.x1 <= op.dx || op.dy + h <= op.y0 || op.y1 <= op.dy;
            assert!(disjoint, "{op:?}");
        }
    }
}

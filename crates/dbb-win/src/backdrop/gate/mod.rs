//! [`ChangeGate`]: does a capture frame show new pixels?
//!
//! The capture's dirty report is no help when an app behind the mirror redraws elsewhere: DWM updates
//! the whole thumbnail and the report covers all of it, though the pixels in the region did not change
//! (an Electron window with a spinner outside the region: a frame for every compositor frame, none of
//! them different). The gate reduces each frame on the GPU and compares what is left with the frame
//! last published:
//!
//! 1. the frame is copied into the top left of a scratch texture with a mip chain, whose size is the
//!    frame's rounded up to a multiple of 8 (every level then halves an even size: exact 2 x 2 averages,
//!    no source row or column left out; the padding is never written, so it stays the same), and
//!    `GenerateMips` fills it;
//! 2. one coarse mip ([`MIP_LEVEL`]: the region at 1/8 of its size, a few thousand texels) is copied
//!    to a staging texture, a fence is signalled behind that copy, and the capture thread waits for the
//!    fence (or for the stop event of the feed) before it maps the texels: the map itself never waits
//!    and the thread never sits inside a driver call that a stop cannot end;
//! 3. the texels are compared with those of the last published frame: no channel apart by more than
//!    [`TOLERANCE`] levels means the same picture, and the frame is dropped like a clean one.
//!
//! The comparison is against the last *published* frame, not the one before: a slow fade is shown as
//! soon as it has moved by more than the tolerance, so what the glass shows is never more than that
//! far from what is behind it. (A first version hashed the texels quantised to 6 bits; on a real
//! desktop texels that sit on a quantisation edge flipped by one level all the time and one frame in
//! five still got through.)

use std::{
    cell::Cell,
    mem::ManuallyDrop,
    time::{Duration, Instant},
};

use windows::{
    core::Interface,
    Win32::{
        Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0},
        Graphics::{
            Direct3D11::{
                ID3D11Device5, ID3D11DeviceContext4, ID3D11Fence, ID3D11ShaderResourceView,
                ID3D11Texture2D, D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE, D3D11_BOX,
                D3D11_CPU_ACCESS_READ, D3D11_FENCE_FLAG_NONE, D3D11_MAPPED_SUBRESOURCE,
                D3D11_MAP_READ, D3D11_RESOURCE_MISC_GENERATE_MIPS, D3D11_TEXTURE2D_DESC,
                D3D11_USAGE_DEFAULT, D3D11_USAGE_STAGING,
            },
            Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC},
        },
        System::Threading::{
            CreateEventW, ResetEvent, SetEvent, WaitForMultipleObjects, WaitForSingleObject,
        },
    },
};

use super::{capture::D3d, geometry::Region};

mod pace;
mod recheck;
mod wait;

pub use pace::Pace;
pub use recheck::{skips_probe, Due, Recheck};
pub use wait::{release_after, PoolWait, WaitHandle};

/// The mip the frame is compared at: 1/8 of the region's size in each direction (an 822 x 111 region
/// gives 103 x 14 texels).
pub const MIP_LEVEL: u32 = 3;

/// Frames of up to twice this many pixels are compared at [`MIP_LEVEL`]; a bigger one one level coarser for every factor
/// of four in its area from there (see [`level_for`]). At 1/8 a pixel of full contrast that changes alone moves its
/// texel by 4 levels, past the [`TOLERANCE`]; on a frame with many more pixels per window that detail is far finer than
/// the eye or the glass's blur, and each level halves the texels that are read back and compared.
pub const DETAIL_PIXELS: u64 = 1_000_000;

/// The largest frame (in pixels) that is gated, a little over 8K UHD: the gate copies the whole frame into its scratch
/// texture (and a mip chain of a third of that more). Larger regions are published as the capture reports them.
pub const MAX_PIXELS: u64 = 40_000_000;

/// The longest the capture thread waits for the GPU to finish the reduction of one frame. Past it the frame is
/// published without the comparison.
const GPU_WAIT_MS: u32 = 500;

/// A Win32 event: the stop event of a feed (manual reset) or the completion event of a fence (auto reset).
pub struct Event(HANDLE);

// SAFETY: an event handle can be waited on and signalled from any thread.
unsafe impl Send for Event {}
// SAFETY: as above.
unsafe impl Sync for Event {}

impl Event {
    /// A new, unsignalled event.
    pub fn new(manual_reset: bool) -> windows::core::Result<Self> {
        // SAFETY: a plain call; the handle is closed in `Drop`.
        unsafe { CreateEventW(None, manual_reset, false, None) }.map(Self)
    }

    /// Signals the event (and leaves it signalled when it is a manual-reset one).
    pub fn set(&self) {
        // SAFETY: the handle is live until `Drop`.
        let _ = unsafe { SetEvent(self.0) };
    }

    /// Clears the event.
    pub fn reset(&self) {
        // SAFETY: the handle is live until `Drop`.
        let _ = unsafe { ResetEvent(self.0) };
    }

    /// Whether the event is signalled now (a manual-reset event stays so).
    pub fn is_set(&self) -> bool {
        // SAFETY: as above; a zero timeout only looks.
        let r = unsafe { WaitForSingleObject(self.0, 0) };
        r == WAIT_OBJECT_0
    }
}

impl Drop for Event {
    fn drop(&mut self) {
        // SAFETY: the handle is ours and not used again.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

/// The most a colour channel of a texel may differ (in levels of 255) for two frames to count as the
/// same picture. A pixel of full contrast that changes alone moves its texel at level 3 by 4 levels, so
/// it is seen.
pub const TOLERANCE: u8 = 3;

/// The mip level used for a region of `w` x `h`: [`MIP_LEVEL`] up to twice [`DETAIL_PIXELS`], one more for every factor
/// of four in the area past that (2M, 8M, 32M pixels), fewer when the region is too small to have that many levels.
pub fn level_for(w: u32, h: u32) -> u32 {
    let smallest = w.min(h).max(1);
    let area = u64::from(w) * u64::from(h);
    let mut level = MIP_LEVEL;
    let mut next = 2 * DETAIL_PIXELS;
    while area >= next {
        level += 1;
        next *= 4;
    }
    level.min(smallest.ilog2())
}

/// Whether a frame of `w` x `h` is small enough for the gate ([`MAX_PIXELS`]).
pub fn gateable(w: u32, h: u32) -> bool {
    u64::from(w) * u64::from(h) <= MAX_PIXELS
}

/// `w` x `h` rounded up to a multiple of `1 << level` in each direction: the scratch texture's size, whose
/// every mip down to `level` halves an even size.
pub fn padded_size(w: u32, h: u32, level: u32) -> (u32, u32) {
    let m = (1u32 << level) - 1;
    ((w + m) & !m, (h + m) & !m)
}

/// The size of mip `level` of the padded scratch texture of a `w` x `h` frame: what is compared.
pub fn mip_size(w: u32, h: u32, level: u32) -> (u32, u32) {
    let (pw, ph) = padded_size(w, h, level);
    (pw >> level, ph >> level)
}

/// Whether a frame is dropped as showing the picture that was published last: not the first frame, not while a tap
/// wants every frame, and only when both pictures are known and the same (another region is never the same).
pub fn gate_drops(seen: Option<&Seen>, last: Option<&Seen>, first: bool, tap: bool) -> bool {
    !first && !tap && matches!((seen, last), (Some(now), Some(then)) if now.same_picture(then))
}

/// What the last published picture is after a frame was handled: the frame's own when it was published (what the
/// glass shows now; unknown, `None`, when it was not reduced), the one before when it was not. The second is the picture
/// that is not needed any more, to hand back to the gate ([`ChangeGate::recycle`]).
pub fn remember(
    published: bool,
    seen: Option<Seen>,
    last: Option<Seen>,
) -> (Option<Seen>, Option<Seen>) {
    if published {
        (seen, last)
    } else {
        (last, seen)
    }
}

/// What a frame was reduced to, for which region.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Seen {
    /// The region the frame was tagged with.
    pub region: Region,
    /// The texels of the mip, BGRA, rows packed.
    pub texels: Vec<u8>,
}

impl Seen {
    /// The same picture: the same region, and no colour channel of any texel apart by more than
    /// [`TOLERANCE`]. The alpha channel is left out (the frame's alpha is forced opaque on its way to the glass).
    pub fn same_picture(&self, other: &Seen) -> bool {
        self.region == other.region
            && self.texels.len() == other.texels.len()
            && self
                .texels
                .as_chunks::<4>()
                .0
                .iter()
                .zip(other.texels.as_chunks::<4>().0)
                .all(|(a, b)| {
                    a[..3]
                        .iter()
                        .zip(&b[..3])
                        .all(|(x, y)| x.abs_diff(*y) <= TOLERANCE)
                })
    }
}

/// The box of a frame of `size` that is looked at: `valid` (the part of the region that lies on the monitor, region-local,
/// see `geometry::valid_rect`) cut to the frame, or the whole frame without one. `None` when nothing of it is left.
fn probe_box(
    valid: Option<(u32, u32, u32, u32)>,
    size: (u32, u32),
) -> Option<(u32, u32, u32, u32)> {
    let (x0, y0, x1, y1) = valid.unwrap_or((0, 0, size.0, size.1));
    let (x1, y1) = (x1.min(size.0), y1.min(size.1));
    (x1 > x0 && y1 > y0).then_some((x0, y0, x1, y1))
}

/// Packs `h` rows of `w` BGRA texels that are `pitch` bytes apart into `out` (cleared first; its allocation is reused).
fn pack_into(out: &mut Vec<u8>, data: &[u8], pitch: usize, w: usize, h: usize) {
    out.clear();
    out.reserve(w * h * 4);
    for row in data.chunks(pitch).take(h) {
        out.extend_from_slice(&row[..(w * 4).min(row.len())]);
    }
}

/// The GPU side: a scratch texture with mips, a staging texture for one of them, a fence that says when the
/// staging copy is done.
pub struct ChangeGate {
    size: (u32, u32),
    level: u32,
    scratch: ID3D11Texture2D,
    view: ID3D11ShaderResourceView,
    staging: ID3D11Texture2D,
    mip: (u32, u32),
    context: ID3D11DeviceContext4,
    fence: ID3D11Fence,
    /// Signalled by `fence` when it reaches the value waited for (auto reset). Taken by `drop`.
    done: ManuallyDrop<Event>,
    /// The last value signalled on `fence`.
    signalled: Cell<u64>,
    /// The highest value registered on `done` (`SetEventOnCompletion`): `fence` signals the event once for each, and the
    /// event is not closed before the fence is past it ([`Drop`]).
    registered: Cell<u64>,
    /// The texel buffer of a [`Seen`] that is not needed any more ([`recycle`](Self::recycle)): the next probe fills it
    /// instead of allocating one.
    spare: Cell<Vec<u8>>,
}

impl ChangeGate {
    /// A gate for frames of `w` x `h` on the capture device. `None` when the device refuses a texture or a fence.
    pub fn new(d3d: &D3d, w: u32, h: u32) -> Option<Self> {
        if w == 0 || h == 0 || !gateable(w, h) {
            return None;
        }
        let level = level_for(w, h);
        let (pw, ph) = padded_size(w, h, level);
        let sample = DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        };
        let scratch_desc = D3D11_TEXTURE2D_DESC {
            Width: pw,
            Height: ph,
            MipLevels: level + 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: sample,
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_RENDER_TARGET.0) as u32,
            MiscFlags: D3D11_RESOURCE_MISC_GENERATE_MIPS.0 as u32,
            ..Default::default()
        };
        let mip = mip_size(w, h, level);
        let staging_desc = D3D11_TEXTURE2D_DESC {
            Width: mip.0,
            Height: mip.1,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: sample,
            Usage: D3D11_USAGE_STAGING,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            ..Default::default()
        };
        let (mut scratch, mut staging, mut view) = (None, None, None);
        // SAFETY: the descriptions are valid and the out pointers live locals.
        unsafe {
            d3d.device
                .CreateTexture2D(&scratch_desc, None, Some(&mut scratch))
                .ok()?;
            d3d.device
                .CreateTexture2D(&staging_desc, None, Some(&mut staging))
                .ok()?;
        }
        let (scratch, staging): (ID3D11Texture2D, ID3D11Texture2D) = (scratch?, staging?);
        // SAFETY: `scratch` is a live texture made with the shader resource bind flag.
        unsafe {
            d3d.device
                .CreateShaderResourceView(&scratch, None, Some(&mut view))
                .ok()?
        };
        let device: ID3D11Device5 = d3d.device.cast().ok()?;
        let context: ID3D11DeviceContext4 = d3d.context.cast().ok()?;
        let mut fence: Option<ID3D11Fence> = None;
        // SAFETY: a plain call with a live out pointer.
        unsafe {
            device
                .CreateFence(0, D3D11_FENCE_FLAG_NONE, &mut fence)
                .ok()?
        };
        let done = Event::new(false).ok()?;
        Some(Self {
            size: (w, h),
            level,
            scratch,
            view: view?,
            staging,
            mip,
            context,
            fence: fence?,
            done: ManuallyDrop::new(done),
            signalled: Cell::new(0),
            registered: Cell::new(0),
            spare: Cell::new(Vec::new()),
        })
    }

    /// Takes back a picture that is not needed any more: its texel buffer serves the next probe.
    pub fn recycle(&self, seen: Seen) {
        self.spare.set(seen.texels);
    }

    /// The frame size the gate was made for.
    pub fn size(&self) -> (u32, u32) {
        self.size
    }

    /// The reduced picture of `texture` (a frame of [`size`](Self::size) on the same device), tagged
    /// `region`. Call it on the capture thread: it waits for the GPU to finish the reduction, on a fence and
    /// not inside `Map`, and `stop` ends the wait. `None` when `stop` is set, the device refuses the copy, the
    /// fence or the map, or the GPU takes longer than [`GPU_WAIT_MS`].
    ///
    /// `valid` (region-local `x0, y0, x1, y1`, `None` for the whole frame) is the part that counts: only it is copied
    /// into the scratch texture, the rest keeps what the scratch held (a constant), so what changes outside it, where
    /// the glass shows repeated edge pixels, does not change the picture.
    pub fn probe(
        &self,
        d3d: &D3d,
        texture: &ID3D11Texture2D,
        region: Region,
        valid: Option<(u32, u32, u32, u32)>,
        stop: &Event,
    ) -> Option<Seen> {
        if stop.is_set() {
            return None;
        }
        let (x0, y0, x1, y1) = probe_box(valid, self.size)?;
        let value = self.submit(d3d, texture, (x0, y0, x1, y1))?;
        if !self.wait_for(value, stop) {
            return None;
        }
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        // SAFETY: `mapped` is a live local; the staging texture is unmapped before it is used again. The copy is
        // complete: the map waits for nothing but the runtime's own bookkeeping of it (`DO_NOT_WAIT` is refused
        // as "still drawing" for a moment after the fence completed, so it is not used).
        unsafe {
            d3d.context
                .Map(&self.staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                .ok()?;
        }
        let (w, h) = (self.mip.0 as usize, self.mip.1 as usize);
        let pitch = mapped.RowPitch as usize;
        // SAFETY: the mapped surface is `h` rows of `RowPitch` bytes, valid until `Unmap`.
        let data = unsafe { std::slice::from_raw_parts(mapped.pData as *const u8, pitch * h) };
        let mut texels = self.spare.take();
        pack_into(&mut texels, data, pitch, w, h);
        // SAFETY: mapped above; `data` is no longer used.
        unsafe { d3d.context.Unmap(&self.staging, 0) };
        Some(Seen { region, texels })
    }

    /// Queues the reduction of the `part` (`x0, y0, x1, y1`) of `texture` and a fence signal behind it, and registers
    /// the completion event for that value. The value; `None` when the device refuses.
    fn submit(
        &self,
        d3d: &D3d,
        texture: &ID3D11Texture2D,
        (x0, y0, x1, y1): (u32, u32, u32, u32),
    ) -> Option<u64> {
        let part = D3D11_BOX {
            left: x0,
            top: y0,
            front: 0,
            right: x1,
            bottom: y1,
            back: 1,
        };
        let value = self.signalled.get() + 1;
        // SAFETY: the box lies inside both textures (the scratch one is at least as big as the frame); the
        // subresource numbers are inside the chains; the fence and the event are live.
        unsafe {
            d3d.context
                .CopySubresourceRegion(&self.scratch, 0, x0, y0, 0, texture, 0, Some(&part));
            d3d.context.GenerateMips(&self.view);
            d3d.context.CopySubresourceRegion(
                &self.staging,
                0,
                0,
                0,
                0,
                &self.scratch,
                self.level,
                None,
            );
            self.context.Signal(&self.fence, value).ok()?;
            self.signalled.set(value);
            d3d.context.Flush();
            // The event is auto reset: one that an earlier value signalled after its probe gave up (a stall past
            // `GPU_WAIT_MS`) would still be set and make the wait below return at once.
            self.done.reset();
            self.fence.SetEventOnCompletion(value, self.done.0).ok()?;
            self.registered.set(value);
        }
        Some(value)
    }

    /// Waits until the GPU has reached `value` on the fence: for at most [`GPU_WAIT_MS`], and not past a set `stop`. The
    /// wait holds no lock of the context: the capture runtime and the shared ring use it meanwhile.
    fn wait_for(&self, value: u64, stop: &Event) -> bool {
        let deadline = Instant::now() + Duration::from_millis(u64::from(GPU_WAIT_MS));
        loop {
            // SAFETY: a plain call on a live fence.
            if unsafe { self.fence.GetCompletedValue() } >= value {
                return true;
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return false;
            }
            let ms = u32::try_from(left.as_millis().max(1)).unwrap_or(GPU_WAIT_MS);
            // SAFETY: both handles are live for the call.
            let woken = unsafe { WaitForMultipleObjects(&[self.done.0, stop.0], false, ms) };
            if woken != WAIT_OBJECT_0 {
                // The stop event, or the time is up.
                return false;
            }
            // The event of this value, or a stale signal of an earlier one: the fence's own count tells.
        }
    }
}

/// A fence that a closer on the thread pool reads (and holds) until the GPU has got past the values registered on its event.
struct HeldFence(ID3D11Fence);

// SAFETY: the fence belongs to a multithread protected device; it is only released on the thread that closes it.
unsafe impl Send for HeldFence {}

impl Drop for ChangeGate {
    fn drop(&mut self) {
        // The fence signals the event once for every value that `submit` registered on it, each when the GPU gets
        // there, and the event must not close before the last of them (a probe that gave up on a stall or a stop leaves
        // some outstanding, and the lower ones signal first). The UI thread drops the gate (a resize, a stop): it never
        // waits for the GPU. When the fence is behind, the event and the fence go to the thread pool, which closes
        // them once the fence is past the highest registered value. Nothing is registered again: the pending
        // registrations signal the event that is handed over.
        // SAFETY: `done` is taken once, here, and not used again.
        let done = unsafe { ManuallyDrop::take(&mut self.done) };
        let fence = HeldFence(self.fence.clone());
        release_after(done, fence, self.registered.get(), |fence| {
            // SAFETY: a plain call on a live fence.
            unsafe { fence.0.GetCompletedValue() }
        });
    }
}

#[cfg(test)]
mod tests;

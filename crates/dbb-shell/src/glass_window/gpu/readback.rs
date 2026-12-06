//! The luma read: canvas rectangles copied into a buffer and mapped without waiting.

use std::sync::{
    atomic::{AtomicU8, Ordering},
    Arc,
};

use dbb_glass::{wgpu, Gpu};

const READ_WAITING: u8 = 0;
const READ_MAPPED: u8 = 1;
const READ_FAILED: u8 = 2;

/// One rectangle of a read: where it is in the canvas and in the buffer.
struct ReadPart {
    origin: [u32; 2],
    w: u32,
    h: u32,
    /// Byte offset in the buffer.
    offset: u64,
    /// Bytes per row in the buffer (a multiple of 256).
    padded: u32,
}

impl ReadPart {
    /// The rectangle's pixels, BGRA, tightly packed.
    fn pixels(&self, mapped: &[u8]) -> Vec<u8> {
        let row = (self.w * 4) as usize;
        let start = self.offset as usize;
        let mut out = Vec::with_capacity(row * self.h as usize);
        for r in 0..self.h as usize {
            let at = start + r * self.padded as usize;
            out.extend_from_slice(&mapped[at..at + row]);
        }
        out
    }
}

/// A read of canvas rectangles into a buffer, mapped asynchronously.
pub(super) struct Readback {
    pub(super) buffer: wgpu::Buffer,
    parts: Vec<ReadPart>,
    state: Arc<AtomicU8>,
    pub(super) epoch: u64,
}

/// At least one rectangle `[x, y, w, h]`, every one non-empty and inside a texture of `size`.
pub(super) fn rects_fit(rects: &[[i32; 4]], size: [u32; 2]) -> bool {
    let (cw, ch) = (size[0] as i32, size[1] as i32);
    !rects.is_empty()
        && rects
            .iter()
            .all(|&[x, y, w, h]| x >= 0 && y >= 0 && w >= 1 && h >= 1 && x + w <= cw && y + h <= ch)
}

/// The parts of the read of `rects` in one buffer, and its size: rows are padded to 256 bytes, so every part starts on
/// the alignment the copy needs.
fn plan_parts(rects: &[[i32; 4]]) -> (Vec<ReadPart>, u64) {
    let mut parts = Vec::with_capacity(rects.len());
    let mut total = 0u64;
    for &[x, y, w, h] in rects {
        let padded = (w as u32 * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        // Rows are padded to 256 bytes, so every part starts on the alignment the copy needs.
        parts.push(ReadPart {
            origin: [x as u32, y as u32],
            w: w as u32,
            h: h as u32,
            offset: total,
            padded,
        });
        total += u64::from(padded) * h as u64;
    }
    (parts, total)
}

/// The copies of `parts` out of `texture` into `buffer`, as one command buffer.
fn encode_copies(
    gpu: &Gpu,
    texture: &wgpu::Texture,
    parts: &[ReadPart],
    buffer: &wgpu::Buffer,
) -> wgpu::CommandBuffer {
    let mut encoder = gpu
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    for p in parts {
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture,
                mip_level: 0,
                origin: wgpu::Origin3d {
                    x: p.origin[0],
                    y: p.origin[1],
                    z: 0,
                },
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: p.offset,
                    bytes_per_row: Some(p.padded),
                    rows_per_image: Some(p.h),
                },
            },
            wgpu::Extent3d {
                width: p.w,
                height: p.h,
                depth_or_array_layers: 1,
            },
        );
    }
    encoder.finish()
}

/// Copies `rects` (`[x, y, w, h]`, all inside `texture`) into one buffer in one submit and asks for it to be mapped,
/// without waiting. `spare` is a buffer of an earlier read to use again when it is big enough (taken only then). `before`
/// is a command buffer that writes `texture` (the pending backdrop copy): it goes into the same submit, ahead of the
/// read, so the read sees what it wrote and costs no submit of its own. `None` for no rectangle or one outside the
/// texture (`before` is submitted alone then).
pub(super) fn begin_read(
    gpu: &Gpu,
    texture: &wgpu::Texture,
    rects: &[[i32; 4]],
    spare: &mut Option<wgpu::Buffer>,
    epoch: u64,
    before: Option<wgpu::CommandBuffer>,
) -> Option<Readback> {
    if !rects_fit(rects, [texture.width(), texture.height()]) {
        if let Some(before) = before {
            gpu.queue.submit([before]);
        }
        return None;
    }
    let (parts, total) = plan_parts(rects);
    let buffer = match spare.take() {
        Some(b) if b.size() >= total => b,
        _ => gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("luma readback"),
            size: total,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        }),
    };
    let encoder = encode_copies(gpu, texture, &parts, &buffer);
    gpu.queue.submit(before.into_iter().chain([encoder]));
    let state = Arc::new(AtomicU8::new(READ_WAITING));
    let done = state.clone();
    buffer.slice(..).map_async(wgpu::MapMode::Read, move |r| {
        done.store(
            if r.is_ok() { READ_MAPPED } else { READ_FAILED },
            Ordering::Release,
        );
    });
    Some(Readback {
        buffer,
        parts,
        state,
        epoch,
    })
}

/// What a look at a read found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ReadLook {
    Waiting,
    Ready,
    Failed,
}

/// Lets wgpu run the callbacks that are due (`PollType::Poll`: it never waits) and says how the read stands.
pub(super) fn look_at_read(gpu: &Gpu, rb: &Readback) -> ReadLook {
    let _ = gpu.device.poll(wgpu::PollType::Poll);
    match rb.state.load(Ordering::Acquire) {
        READ_WAITING => ReadLook::Waiting,
        READ_MAPPED => ReadLook::Ready,
        _ => ReadLook::Failed,
    }
}

/// The pixels of a mapped read, and its buffer, unmapped, for the next read.
pub(super) fn finish_read(rb: Readback) -> Option<(Vec<Vec<u8>>, wgpu::Buffer)> {
    let mapped = rb.buffer.slice(..).get_mapped_range().ok()?;
    let out = rb.parts.iter().map(|p| p.pixels(&mapped)).collect();
    drop(mapped);
    rb.buffer.unmap();
    Some((out, rb.buffer))
}

/// What [`Render::poll_readback`] found.
#[derive(Debug)]
pub enum ReadState {
    /// No read in flight (or it went stale or failed).
    Idle,
    /// The GPU has not finished it yet.
    Waiting,
    /// The pixels of every rectangle, in the order asked.
    Done(Vec<Vec<u8>>),
}

//! One buffer for the uniforms of many items, so the uniform writes of a frame are one `write_buffer` and not one each.
//!
//! Why: on DX12 every `write_buffer` call is a copy command and a pair of barriers of its own, about 1 us of engine
//! time each (`docs/gpu-pass.md` section 8). A dock frame wrote 18 small uniforms, 15 to 20 % of what the frame cost the
//! GPU, for a few kilobytes of data. Here the items' uniforms are slots of 256-byte-aligned pages (a buffer binding
//! offset must be aligned), the data is kept in a CPU copy, and a [`UniformArena::end_batch`] uploads the changed span of
//! each page in one write. Outside a batch a write is uploaded at once, as a buffer of its own would be.

use std::{
    num::NonZeroU64,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

/// Slots in one page (one buffer).
const PAGE_SLOTS: u64 = 64;

/// The tests read the pages back.
const PAGE_USAGE: wgpu::BufferUsages = if cfg!(test) {
    wgpu::BufferUsages::UNIFORM
        .union(wgpu::BufferUsages::COPY_DST)
        .union(wgpu::BufferUsages::COPY_SRC)
} else {
    wgpu::BufferUsages::UNIFORM.union(wgpu::BufferUsages::COPY_DST)
};

struct Page {
    buffer: wgpu::Buffer,
    /// What the buffer holds, or will hold once `dirty` is uploaded.
    shadow: Vec<u8>,
    /// Byte span of `shadow` not uploaded yet.
    dirty: Option<(usize, usize)>,
}

struct Inner {
    device: wgpu::Device,
    /// Bytes between two slots: the device's uniform offset alignment.
    stride: u64,
    batched: bool,
    pages: Vec<Page>,
    /// Slots given back, as (page, first unit, units).
    free: Vec<(usize, u64, u64)>,
    /// Units handed out from the last page that were never freed.
    used_in_last: u64,
}

/// The shared pages of uniform slots of one device. Cloning shares them.
#[derive(Clone)]
pub(crate) struct UniformArena(Arc<Mutex<Inner>>);

/// A range of an arena page a bind group binds as a uniform buffer. Given back to the arena when dropped.
pub(crate) struct UniformSlot {
    arena: UniformArena,
    buffer: wgpu::Buffer,
    page: usize,
    index: u64,
    units: u64,
    offset: u64,
    size: u64,
}

fn lock(inner: &Mutex<Inner>) -> MutexGuard<'_, Inner> {
    inner.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Page {
    fn mark(&mut self, from: usize, to: usize) {
        self.dirty = Some(match self.dirty {
            Some((lo, hi)) => (lo.min(from), hi.max(to)),
            None => (from, to),
        });
    }

    fn upload(&mut self, queue: &wgpu::Queue) {
        if let Some((lo, hi)) = self.dirty.take() {
            queue.write_buffer(&self.buffer, lo as u64, &self.shadow[lo..hi]);
        }
    }
}

impl Inner {
    /// `units` consecutive strides of one page: a freed slot of that size, else fresh ones.
    fn take_slot(&mut self, units: u64) -> (usize, u64) {
        if let Some(at) = self.free.iter().position(|f| f.2 == units) {
            let (page, index, _) = self.free.swap_remove(at);
            return (page, index);
        }
        if self.pages.is_empty() || self.used_in_last + units > PAGE_SLOTS {
            let size = self.stride * PAGE_SLOTS;
            let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("uniform arena page"),
                size,
                usage: PAGE_USAGE,
                mapped_at_creation: false,
            });
            self.pages.push(Page {
                buffer,
                shadow: vec![0; size as usize],
                dirty: None,
            });
            self.used_in_last = 0;
        }
        self.used_in_last += units;
        (self.pages.len() - 1, self.used_in_last - units)
    }

    fn upload_all(&mut self, queue: &wgpu::Queue) {
        for page in &mut self.pages {
            page.upload(queue);
        }
    }
}

impl UniformArena {
    pub(crate) fn new(device: &wgpu::Device) -> Self {
        let stride = u64::from(device.limits().min_uniform_buffer_offset_alignment).max(16);
        Self(Arc::new(Mutex::new(Inner {
            device: device.clone(),
            stride,
            batched: false,
            pages: Vec::new(),
            free: Vec::new(),
            used_in_last: 0,
        })))
    }

    /// A slot of `size` bytes holding `bytes` (zero-padded to `size`). It takes whole strides (256 bytes on DX12).
    ///
    /// # Panics
    /// When `size` is 0 or over a page, or `bytes` is longer than `size`.
    pub(crate) fn alloc(&self, queue: &wgpu::Queue, size: u64, bytes: &[u8]) -> UniformSlot {
        let mut inner = lock(&self.0);
        let units = size.div_ceil(inner.stride);
        assert!(
            size > 0 && units <= PAGE_SLOTS && bytes.len() as u64 <= size,
            "uniform slot of {size} bytes ({} given, stride {})",
            bytes.len(),
            inner.stride
        );
        let (page, index) = inner.take_slot(units);
        let offset = index * inner.stride;
        let (lo, hi) = (offset as usize, (offset + units * inner.stride) as usize);
        let p = &mut inner.pages[page];
        p.shadow[lo..hi].fill(0);
        p.shadow[lo..lo + bytes.len()].copy_from_slice(bytes);
        p.mark(lo, hi);
        let buffer = p.buffer.clone();
        if !inner.batched {
            inner.upload_all(queue);
        }
        UniformSlot {
            arena: self.clone(),
            buffer,
            page,
            index,
            units,
            offset,
            size,
        }
    }

    /// Starts collecting writes: they reach the GPU at [`end_batch`](Self::end_batch).
    pub(crate) fn begin_batch(&self) {
        lock(&self.0).batched = true;
    }

    /// Uploads what the batch changed, one write per page, and goes back to writing at once.
    pub(crate) fn end_batch(&self, queue: &wgpu::Queue) {
        let mut inner = lock(&self.0);
        inner.batched = false;
        inner.upload_all(queue);
    }
}

impl UniformSlot {
    /// The slot as a bind group resource.
    pub(crate) fn binding(&self) -> wgpu::BindingResource<'_> {
        wgpu::BindingResource::Buffer(wgpu::BufferBinding {
            buffer: &self.buffer,
            offset: self.offset,
            size: NonZeroU64::new(self.size),
        })
    }

    /// Sets the slot's first `bytes.len()` bytes. Unchanged bytes cost nothing.
    pub(crate) fn write(&self, queue: &wgpu::Queue, bytes: &[u8]) {
        let mut inner = lock(&self.arena.0);
        assert!(bytes.len() as u64 <= self.size && bytes.len().is_multiple_of(4));
        let batched = inner.batched;
        let lo = self.offset as usize;
        let page = &mut inner.pages[self.page];
        if page.shadow[lo..lo + bytes.len()] != *bytes {
            page.shadow[lo..lo + bytes.len()].copy_from_slice(bytes);
            page.mark(lo, lo + bytes.len());
        }
        if !batched {
            inner.upload_all(queue);
        }
    }
}

impl Drop for UniformSlot {
    fn drop(&mut self) {
        lock(&self.arena.0)
            .free
            .push((self.page, self.index, self.units));
    }
}

#[cfg(test)]
mod tests;

//! The arena's slots, paging and batching. Skipped without a DX12 adapter.

use super::*;
use crate::gpu::Gpu;

fn gpu() -> Option<Gpu> {
    Gpu::new(wgpu::Backends::DX12).ok()
}

/// The bytes `slot` holds on the GPU.
fn read(gpu: &Gpu, slot: &UniformSlot) -> Vec<u8> {
    let copy = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("arena test read"),
        size: slot.units * slot.arena.stride(),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = gpu.device.create_command_encoder(&Default::default());
    encoder.copy_buffer_to_buffer(&slot.buffer, slot.offset, &copy, 0, copy.size());
    gpu.queue.submit([encoder.finish()]);
    copy.slice(..)
        .map_async(wgpu::MapMode::Read, |r| r.expect("map"));
    gpu.wait();
    let bytes = copy.slice(..).get_mapped_range().expect("range").to_vec();
    bytes[..slot.size as usize].to_vec()
}

impl UniformArena {
    fn stride(&self) -> u64 {
        lock(&self.0).stride
    }
}

#[test]
fn slots_are_whole_strides_of_one_page() {
    let Some(gpu) = gpu() else {
        eprintln!("no DX12 adapter: skipped");
        return;
    };
    let arena = UniformArena::new(&gpu.device);
    let stride = arena.stride();
    let a = arena.alloc(&gpu.queue, 80, &[1; 80]);
    let b = arena.alloc(&gpu.queue, stride + 4, &[2; 84]);
    let c = arena.alloc(&gpu.queue, 208, &[3; 208]);
    assert_eq!((a.offset, b.offset, c.offset), (0, stride, 3 * stride));
    assert_eq!((a.units, b.units, c.units), (1, 2, 1));
    assert_eq!(read(&gpu, &a), vec![1; 80]);
    assert_eq!(&read(&gpu, &b)[..84], &[2; 84]);
    assert_eq!(read(&gpu, &c), vec![3; 208]);
    assert_eq!(gpu.error_count(), 0);
}

#[test]
fn a_freed_slot_is_reused_zeroed_and_a_full_page_starts_the_next() {
    let Some(gpu) = gpu() else {
        return;
    };
    let arena = UniformArena::new(&gpu.device);
    let first = arena.alloc(&gpu.queue, 80, &[9; 80]);
    let at = (first.page, first.offset);
    drop(first);
    let again = arena.alloc(&gpu.queue, 80, &[]);
    assert_eq!((again.page, again.offset), at, "the freed slot comes back");
    assert_eq!(
        read(&gpu, &again),
        vec![0; 80],
        "and holds zeros, not what it held"
    );
    let rest: Vec<_> = (1..PAGE_SLOTS)
        .map(|_| arena.alloc(&gpu.queue, 80, &[]))
        .collect();
    assert!(rest.iter().all(|s| s.page == 0));
    let next = arena.alloc(&gpu.queue, 80, &[]);
    assert_eq!((next.page, next.offset), (1, 0), "page 0 is full");
    assert_eq!(gpu.error_count(), 0);
}

#[test]
fn a_batch_reaches_the_gpu_in_one_write_at_its_end() {
    let Some(gpu) = gpu() else {
        return;
    };
    let arena = UniformArena::new(&gpu.device);
    let a = arena.alloc(&gpu.queue, 80, &[1; 80]);
    let b = arena.alloc(&gpu.queue, 80, &[1; 80]);
    arena.begin_batch();
    a.write(&gpu.queue, &[5; 80]);
    b.write(&gpu.queue, &[6; 80]);
    assert_eq!(
        read(&gpu, &a),
        vec![1; 80],
        "nothing is uploaded inside the batch"
    );
    let stride = arena.stride() as usize;
    assert_eq!(lock(&arena.0).pages[0].dirty, Some((0, 80 + stride)));
    arena.end_batch(&gpu.queue);
    assert_eq!(lock(&arena.0).pages[0].dirty, None);
    assert_eq!((read(&gpu, &a), read(&gpu, &b)), (vec![5; 80], vec![6; 80]));
    // Outside a batch a write is uploaded at once, and the same bytes are not written again.
    a.write(&gpu.queue, &[7; 80]);
    assert_eq!(read(&gpu, &a), vec![7; 80]);
    arena.begin_batch();
    a.write(&gpu.queue, &[7; 80]);
    assert_eq!(
        lock(&arena.0).pages[0].dirty,
        None,
        "unchanged bytes mark nothing"
    );
    arena.end_batch(&gpu.queue);
    assert_eq!(gpu.error_count(), 0);
}

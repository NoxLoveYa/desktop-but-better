//! The ring against a real DX12 device: frames written on the capture device arrive whole in a wgpu texture through
//! `copy_to`, and a slot owes the writer fence B's value only when the glass queue read it (the writer never waits on
//! the GPU: a slot whose read has not run is skipped). Skipped when there is no DX12 adapter. No window and no desktop
//! capture.

use super::*;
use crate::backdrop::{gate::PoolWait, share::slots::Phase};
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
        token: None,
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
        self.try_write(&self.ring, pixels).expect("a free slot")
    }

    /// The same into `ring`; `None` when the frame was dropped.
    fn try_write(&self, ring: &SharedRing, pixels: &[u8]) -> Option<(u64, usize)> {
        match self.write_into(ring, pixels) {
            Written::Slot { seq, slot } => Some((seq, slot)),
            _ => None,
        }
    }

    /// The same into `ring`, with what the ring said.
    fn write_into(&self, ring: &SharedRing, pixels: &[u8]) -> Written {
        self.write_at(ring, pixels, ring.epoch())
    }

    /// The same for a writer of `epoch`.
    fn write_at(&self, ring: &SharedRing, pixels: &[u8], epoch: u64) -> Written {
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
        ring.write(&src, &[all], 0, region, epoch)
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
    // Once fence B has reached the read, the slot the glass released is the first free one again (the writer never
    // waits on the GPU: before that it would take another slot).
    rig.gpu.wait();
    let (_, second) = rig.write(&pattern(2));
    assert_eq!(second, slot, "the first free slot is reused");
    assert_eq!(rig.slot_state(slot).1, 0, "the writer took the debt");
    assert_eq!(rig.read_back(&backdrop), pattern(1));
    assert_eq!(rig.gpu.error_count(), 0);
}

#[test]
fn a_slot_whose_read_has_not_run_is_not_rewritten_and_with_none_left_the_frame_is_dropped() {
    let Some(rig) = rig() else { return };
    // A read that was never submitted: its fence B value is not reached. (The old writer queued a GPU wait for it and
    // could freeze both queues.)
    let never = 1 << 40;
    for _ in 0..SLOTS {
        let (_, slot) = rig.write(&pattern(1));
        drop(rig.ring.take().expect("the frame"));
        lock(&rig.ring.state).slots[slot].read_done = never;
    }
    assert_eq!(
        rig.write_into(&rig.ring, &pattern(2)),
        Written::NoSlot { until: Some(never) },
        "the frame says which fence value frees a slot"
    );
    assert_eq!(rig.ring.stats().dropped, 1);
    assert!(!rig.ring.has_pending());
    // A later read completes (fence values only grow): the slots are free again.
    // SAFETY: a plain call on a live fence.
    unsafe { rig.ring.fence_b.Signal(never) }.expect("signal fence B from the CPU");
    assert!(rig.try_write(&rig.ring, &pattern(3)).is_some());
}

/// The frame that found no slot is the last of its change: the ring wakes its writer when fence B reaches the value
/// the slots wait for, and the frame, written again, is published. Nothing runs before.
#[test]
fn fence_b_wakes_the_writer_of_a_frame_that_found_no_slot() {
    let Some(rig) = rig() else { return };
    let value = 1 << 40;
    for _ in 0..SLOTS {
        let (_, slot) = rig.write(&pattern(1));
        drop(rig.ring.take().expect("the frame"));
        lock(&rig.ring.state).slots[slot].read_done = value;
    }
    let Written::NoSlot { until: Some(until) } = rig.write_into(&rig.ring, &pattern(2)) else {
        panic!("every slot waits for fence B");
    };
    let (tx, rx) = std::sync::mpsc::channel();
    let wait = PoolWait::new(move || {
        let _ = tx.send(());
    })
    .expect("wait");
    let event = wait.handle().arm().expect("armed");
    assert!(rig.ring.notify_slot_free(until, event));
    assert!(
        rx.recv_timeout(std::time::Duration::from_millis(80))
            .is_err(),
        "no slot is free yet: nothing runs"
    );
    // SAFETY: a plain call on a live fence.
    unsafe { rig.ring.fence_b.Signal(until) }.expect("signal fence B from the CPU");
    rx.recv_timeout(std::time::Duration::from_secs(2))
        .expect("fence B reached the value: the writer is woken");
    assert!(
        rig.try_write(&rig.ring, &pattern(2)).is_some(),
        "the frame is published"
    );
    // A value fence B is already past signals at once.
    wait.handle().arm();
    assert!(rig.ring.notify_slot_free(0, wait.event()));
    rx.recv_timeout(std::time::Duration::from_secs(2))
        .expect("at once");
}

/// A glass that holds every slot frees one only by its release: there is no fence value to wait for. A writer of an old
/// epoch is refused for good.
#[test]
fn with_every_slot_held_there_is_nothing_to_wait_for_and_an_old_epoch_is_lost() {
    let Some(rig) = rig() else { return };
    let mut held = Vec::new();
    for _ in 0..SLOTS {
        rig.write(&pattern(1));
        held.push(rig.ring.take().expect("the frame"));
    }
    assert_eq!(
        rig.write_into(&rig.ring, &pattern(2)),
        Written::NoSlot { until: None }
    );
    drop(held);
    let old = rig.ring.epoch();
    rig.ring.discard_pending();
    assert_eq!(
        rig.write_at(&rig.ring, &pattern(3), old),
        Written::Lost,
        "the session of that writer is over"
    );
}

#[test]
fn two_rings_on_one_device_do_not_wait_for_each_other_while_the_reader_holds_a_slot() {
    let Some(rig) = rig() else { return };
    let handles = GpuHandles {
        device: rig.gpu.device.clone(),
        token: None,
    };
    let other = SharedRing::new(&handles, &rig.d3d, (W, H)).expect("a second ring on the device");
    let (back_a, back_b) = (
        rig.gpu.backdrop_texture("test backdrop a", W, H, FORMAT),
        rig.gpu.backdrop_texture("test backdrop b", W, H, FORMAT),
    );
    // The reader holds the first frame of ring A, unread.
    let (_, held_slot) = rig.write(&pattern(1));
    let mut held = rig.ring.take().expect("the frame");
    for seed in 2..40 {
        let (_, a) = rig.write(&pattern(seed));
        assert_ne!(a, held_slot, "the held slot is never written");
        assert!(rig.try_write(&other, &pattern(seed)).is_some());
    }
    rig.read_into(&mut held, &back_a);
    assert_eq!(
        rig.read_back(&back_a),
        pattern(1),
        "the held frame is whole"
    );
    drop(held);
    let mut newest = other.take().expect("the newest frame of ring B");
    rig.read_into(&mut newest, &back_b);
    assert_eq!(rig.read_back(&back_b), pattern(39));
    assert_eq!(other.stats().dropped, 0);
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

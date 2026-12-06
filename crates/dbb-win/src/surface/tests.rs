use super::*;

#[test]
fn the_device_asks_for_small_descriptor_heaps_and_small_memory_blocks() {
    let wanted = device_limits();
    let default = wgpu::Limits::default();
    assert!(wanted.max_non_sampler_bindings < default.max_non_sampler_bindings / 16);
    assert_eq!(
        wgpu::Limits {
            max_non_sampler_bindings: default.max_non_sampler_bindings,
            ..wanted.clone()
        },
        default
    );

    // On a real adapter: the device keeps the limit, and the allocator's blocks are the small ones (DX12 only; the
    // test is skipped without an adapter).
    let Ok(device) = LayerDevice::headless("dbb-win test") else {
        eprintln!("no DX12 adapter: skipped");
        return;
    };
    assert_eq!(
        device.gpu.device.limits().max_non_sampler_bindings,
        wanted.max_non_sampler_bindings
    );
    let buffer = device.gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("probe"),
        size: 256,
        usage: wgpu::BufferUsages::UNIFORM,
        mapped_at_creation: false,
    });
    if let Some(report) = device.gpu.device.generate_allocator_report() {
        let reserved = report.total_reserved_bytes;
        assert!(
            reserved > 0 && reserved <= 64 << 20,
            "the first blocks are small, got {reserved} bytes"
        );
    }
    drop(buffer);
}

#[test]
fn config_is_vsynced_with_one_frame_of_latency_and_never_empty() {
    let vsync = choose_present_mode(PresentRequest::default(), &[]).used;
    let c = surface_config(
        FORMAT,
        wgpu::CompositeAlphaMode::PreMultiplied,
        vsync,
        [0, 0],
    );
    assert_eq!((c.width, c.height), (1, 1));
    assert_eq!(c.format, FORMAT);
    assert_eq!(c.alpha_mode, wgpu::CompositeAlphaMode::PreMultiplied);
    assert_eq!(c.present_mode, wgpu::PresentMode::AutoVsync);
    assert_eq!(c.desired_maximum_frame_latency, 1);
    let c = surface_config(
        wgpu::TextureFormat::Bgra8Unorm,
        wgpu::CompositeAlphaMode::Opaque,
        wgpu::PresentMode::AutoVsync,
        [560, 880],
    );
    assert_eq!((c.width, c.height), (560, 880));
}

#[test]
fn the_default_request_is_auto_vsync_whatever_the_surface_offers() {
    use wgpu::PresentMode::{AutoVsync, Fifo, Immediate, Mailbox};
    assert_eq!(PresentRequest::default(), PresentRequest::AutoVsync);
    let all = [Fifo, Mailbox, Immediate];
    let c = choose_present_mode(PresentRequest::AutoVsync, &all);
    assert_eq!(c.used, AutoVsync);
    assert!(!c.fell_back());
}

#[test]
fn mailbox_is_used_when_offered_and_falls_back_to_auto_vsync_when_not() {
    use wgpu::PresentMode::{AutoVsync, Fifo, Immediate, Mailbox};
    let c = choose_present_mode(PresentRequest::Mailbox, &[Fifo, Mailbox]);
    assert_eq!((c.used, c.fell_back()), (Mailbox, false));
    let c = choose_present_mode(PresentRequest::Mailbox, &[Fifo, Immediate]);
    assert_eq!((c.used, c.fell_back()), (AutoVsync, true));
    assert_eq!(c.requested, PresentRequest::Mailbox);
}

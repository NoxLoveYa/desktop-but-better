//! The GPU reduction on a real capture device. Skipped without a hardware adapter.

use windows::Win32::{
    Foundation::GetHandleInformation, Graphics::Direct3D11::D3D11_SUBRESOURCE_DATA,
};

use super::*;

/// A `w` x `h` frame texture whose pixels are `paint(x, y)` (B, G, R, A).
fn frame(d3d: &D3d, w: u32, h: u32, paint: impl Fn(u32, u32) -> [u8; 4]) -> ID3D11Texture2D {
    let mut data = vec![0u8; (w * h * 4) as usize];
    for y in 0..h {
        for x in 0..w {
            let i = ((y * w + x) * 4) as usize;
            data[i..i + 4].copy_from_slice(&paint(x, y));
        }
    }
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
        ..Default::default()
    };
    let init = D3D11_SUBRESOURCE_DATA {
        pSysMem: data.as_ptr() as *const _,
        SysMemPitch: w * 4,
        SysMemSlicePitch: 0,
    };
    let mut t = None;
    // SAFETY: valid description, initial data alive for the call.
    unsafe { d3d.device.CreateTexture2D(&desc, Some(&init), Some(&mut t)) }.expect("texture");
    t.expect("texture")
}

/// The gradient the GPU tests draw on.
fn gradient(x: u32, y: u32, drift: u8) -> [u8; 4] {
    [(x / 4) as u8, (y * 2) as u8, 90 + drift, 255]
}

/// A device and a gate for `w` x `h`, or `None` (skipped) without hardware.
fn gate_for(w: u32, h: u32) -> Option<(D3d, ChangeGate, Event)> {
    let Ok(d3d) = D3d::new() else {
        eprintln!("no D3D11 hardware device: skipped");
        return None;
    };
    let Some(gate) = ChangeGate::new(&d3d, w, h) else {
        eprintln!("the device refuses the gate textures: skipped");
        return None;
    };
    Some((d3d, gate, Event::new(true).expect("event")))
}

/// The GPU half on a real device: the same frame twice is the same picture, a block of 8 x 8 pixels
/// changed to white is another one wherever it sits, and a one-level drift is not.
#[test]
fn the_gpu_reduction_sees_a_block_change_and_ignores_a_repeat() {
    let (w, h) = (822u32, 111u32);
    let Some((d3d, gate, stop)) = gate_for(w, h) else {
        return;
    };
    let region = Region { x: 0, y: 0, w, h };
    let make = |block: Option<(u32, u32)>, drift: u8| {
        frame(&d3d, w, h, |x, y| match block {
            Some((bx, by)) if (bx..bx + 8).contains(&x) && (by..by + 8).contains(&y) => [255; 4],
            _ => gradient(x, y, drift),
        })
    };
    let probe = |t: &ID3D11Texture2D| gate.probe(&d3d, t, region, None, &stop).expect("probe");
    let base = probe(&make(None, 0));
    // 822 x 111 is padded to 824 x 112: 103 x 14 texels at level 3.
    assert_eq!(base.texels.len(), 103 * 14 * 4);
    assert!(base.same_picture(&probe(&make(None, 0))));
    assert!(
        base.same_picture(&probe(&make(None, 1))),
        "one level of drift"
    );
    for at in [(100, 50), (0, 0), (814, 103)] {
        assert!(
            !base.same_picture(&probe(&make(Some(at), 0))),
            "a block at {at:?} must be seen"
        );
    }
}

#[test]
fn the_probe_box_is_the_valid_part_cut_to_the_frame() {
    assert_eq!(probe_box(None, (100, 40)), Some((0, 0, 100, 40)));
    assert_eq!(
        probe_box(Some((0, 0, 100, 37)), (100, 40)),
        Some((0, 0, 100, 37))
    );
    assert_eq!(
        probe_box(Some((5, 0, 300, 90)), (100, 40)),
        Some((5, 0, 100, 40)),
        "never past the frame"
    );
    assert_eq!(probe_box(Some((50, 0, 50, 10)), (100, 40)), None);
    assert_eq!(probe_box(Some((120, 0, 200, 10)), (100, 40)), None);
}

/// Pixels outside `valid` (a window below the top bar's strip, the other side of a monitor edge) do not change the
/// picture; pixels inside still do.
#[test]
fn a_change_outside_the_valid_box_is_not_seen() {
    let (w, h) = (822u32, 111u32);
    let Some((d3d, gate, stop)) = gate_for(w, h) else {
        return;
    };
    let region = Region { x: 0, y: 0, w, h };
    let valid = Some((0, 0, w, 40));
    let probe = |t: &ID3D11Texture2D| gate.probe(&d3d, t, region, valid, &stop).expect("probe");
    let make = |block: Option<(u32, u32)>| {
        frame(&d3d, w, h, |x, y| match block {
            Some((bx, by)) if (bx..bx + 8).contains(&x) && (by..by + 8).contains(&y) => [255; 4],
            _ => gradient(x, y, 0),
        })
    };
    let base = probe(&make(None));
    for at in [(100, 60), (0, 103), (814, 80)] {
        assert!(
            base.same_picture(&probe(&make(Some(at)))),
            "a block at {at:?} is outside the box"
        );
    }
    for at in [(100, 10), (0, 0), (814, 31)] {
        assert!(
            !base.same_picture(&probe(&make(Some(at)))),
            "a block at {at:?} is inside the box"
        );
    }
}

/// A set stop event ends the probe at once, before it queues any GPU work; cleared, nothing is left over.
#[test]
fn a_stopped_probe_returns_nothing() {
    let (w, h) = (64u32, 32u32);
    let Some((d3d, gate, stop)) = gate_for(w, h) else {
        return;
    };
    let region = Region { x: 0, y: 0, w, h };
    let t = frame(&d3d, w, h, |x, y| gradient(x, y, 0));
    stop.set();
    assert!(gate.probe(&d3d, &t, region, None, &stop).is_none());
    let live = Event::new(true).expect("event");
    assert!(gate.probe(&d3d, &t, region, None, &live).is_some());
    assert!(
        gate.probe(&d3d, &t, region, None, &live).is_some(),
        "a second probe waits for its own value"
    );
}

/// On an odd size the mip chain of the frame itself would skip rows and columns (111 -> 55 -> 27 -> 13
/// samples bilinearly, some source rows with no weight at all): a one-pixel line must still be seen
/// wherever it falls.
#[test]
fn a_one_pixel_line_is_seen_on_an_odd_size() {
    let (w, h) = (822u32, 111u32);
    let Some((d3d, gate, stop)) = gate_for(w, h) else {
        return;
    };
    let region = Region { x: 0, y: 0, w, h };
    let probe = |t: &ID3D11Texture2D| gate.probe(&d3d, t, region, None, &stop).expect("probe");
    let base = probe(&frame(&d3d, w, h, |x, y| gradient(x, y, 0)));
    for row in 0..h {
        let line = frame(&d3d, w, h, |x, y| {
            if y == row {
                [255; 4]
            } else {
                gradient(x, y, 0)
            }
        });
        let seen = probe(&line);
        // A row where the gradient is white anyway cannot show; none of these is.
        assert!(
            !base.same_picture(&seen),
            "a white row at y={row} must be seen"
        );
    }
    for col in 0..w {
        let line = frame(&d3d, w, h, |x, y| {
            if x == col {
                [255; 4]
            } else {
                gradient(x, y, 0)
            }
        });
        assert!(
            !base.same_picture(&probe(&line)),
            "a white column at x={col} must be seen"
        );
    }
}

/// A completion event that an earlier probe left set (it gave up on a stall past `GPU_WAIT_MS` and the GPU got there
/// afterwards) does not turn the gate off: the next probe waits for its own value.
#[test]
fn a_stale_completion_signal_does_not_turn_the_gate_off() {
    let (w, h) = (64u32, 32u32);
    let Some((d3d, gate, stop)) = gate_for(w, h) else {
        return;
    };
    let region = Region { x: 0, y: 0, w, h };
    let t = frame(&d3d, w, h, |x, y| gradient(x, y, 0));
    for round in 0..5 {
        gate.done.set();
        assert!(
            gate.probe(&d3d, &t, region, None, &stop).is_some(),
            "probe {round} with a stale signal"
        );
    }
}

/// The 4K region of a big popup: past the old 1 M pixel cap, now gated at a coarser level. A block of the size one texel
/// covers is seen wherever it sits, a repeat and a drift of one level are not.
#[test]
fn a_region_past_the_old_cap_is_gated_at_a_coarser_level() {
    let (w, h) = (2000u32, 1100u32);
    assert!(u64::from(w) * u64::from(h) > 1_000_000 && level_for(w, h) == 4);
    let Some((d3d, gate, stop)) = gate_for(w, h) else {
        return;
    };
    let region = Region { x: 0, y: 0, w, h };
    let make = |block: Option<(u32, u32)>, drift: u8| {
        frame(&d3d, w, h, |x, y| match block {
            Some((bx, by)) if (bx..bx + 16).contains(&x) && (by..by + 16).contains(&y) => [255; 4],
            _ => gradient(x, y, drift),
        })
    };
    let probe = |t: &ID3D11Texture2D| gate.probe(&d3d, t, region, None, &stop).expect("probe");
    let base = probe(&make(None, 0));
    // 2000 x 1100 is padded to 2000 x 1104 at level 4: 125 x 69 texels.
    assert_eq!(base.texels.len(), 125 * 69 * 4);
    assert!(base.same_picture(&probe(&make(None, 0))));
    assert!(
        base.same_picture(&probe(&make(None, 1))),
        "one level of drift"
    );
    for at in [(1000, 500), (0, 0), (1984, 1084)] {
        assert!(
            !base.same_picture(&probe(&make(Some(at), 0))),
            "a block at {at:?} must be seen"
        );
    }
    // A bar under the old cap is still reduced at the old level, texel for texel as before.
    assert_eq!(mip_size(822, 111, level_for(822, 111)), (103, 14));
}

/// Whether the handle is still open (a closed one is refused; a number reused by another object looks open, so this only
/// proves "not closed yet", never "closed").
fn is_open(handle: HANDLE) -> bool {
    let mut flags = 0;
    // SAFETY: a plain query of a handle number; a closed one is an error.
    unsafe { GetHandleInformation(handle, &mut flags) }.is_ok()
}

/// A gate that is dropped while the GPU still owes its last fence value does not wait for it (the UI thread drops
/// gates): the closer on the pool holds its event until the fence gets there, and registers nothing again.
#[test]
fn dropping_a_gate_does_not_wait_for_the_fence_it_signalled() {
    let (w, h) = (1920u32, 600u32);
    let Some((d3d, gate, _)) = gate_for(w, h) else {
        return;
    };
    let t = frame(&d3d, w, h, |x, y| gradient(x, y, 0));
    let value = gate
        .submit(&d3d, &t, (0, 0, w, h))
        .expect("the reduction is queued");
    assert_eq!(gate.registered.get(), value, "the registration is noted");
    let fence = gate.fence.clone();
    let context = gate.context.clone();
    let done = gate.done.0;
    // A higher registration on the same event for a value the GPU never reaches by itself, as an earlier probe that timed
    // out leaves one pending behind the later ones: the old drop waited `GPU_WAIT_MS` for it.
    let never = value + (1 << 40);
    // SAFETY: a plain call on a live fence and event.
    unsafe { fence.SetEventOnCompletion(never, done) }.expect("registered");
    gate.registered.set(never);
    let started = Instant::now();
    drop(gate);
    assert!(
        started.elapsed() < Duration::from_millis(100),
        "the drop waited {:?}",
        started.elapsed()
    );
    // The reduction runs on and signals the event for the lower value: the event stays open for the higher one.
    let deadline = Instant::now() + Duration::from_secs(5);
    // SAFETY: a plain call on a live fence.
    while unsafe { fence.GetCompletedValue() } < value {
        assert!(Instant::now() < deadline, "the reduction never ran");
        std::thread::sleep(Duration::from_millis(5));
    }
    std::thread::sleep(Duration::from_millis(100));
    assert!(is_open(done), "closed while a registration was pending");
    // Then the value the closer waits for is signalled: it closes the event (no crash, no leak that a later signal
    // would hit).
    // SAFETY: plain calls on a live fence and context.
    unsafe {
        context.Signal(&fence, never).expect("signal");
        d3d.context.Flush();
    }
    let deadline = Instant::now() + Duration::from_secs(5);
    // SAFETY: a plain call on a live fence.
    while unsafe { fence.GetCompletedValue() } < never {
        assert!(Instant::now() < deadline, "the fence never got there");
        std::thread::sleep(Duration::from_millis(5));
    }
}

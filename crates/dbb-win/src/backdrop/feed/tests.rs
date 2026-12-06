use super::handler::{held_is_current, Held};
use super::*;
use crate::clock::dwm_flush;

#[test]
fn a_frame_of_a_window_that_has_not_taken_its_size_is_not_a_frame_of_the_region() {
    let region = Region {
        x: 0,
        y: 0,
        w: 300,
        h: 60,
    };
    let size = (300, 60);
    assert_eq!(frame_fit(size, size, region), Fit::Fits);
    // The pool's buffers have the region's size while the window is still one pixel: the content tells.
    assert_eq!(frame_fit(size, (1, 1), region), Fit::WrongContent);
    assert_eq!(frame_fit(size, (300, 1), region), Fit::WrongContent);
    // A buffer of another size with the right content (an old pool): only the GPU ring refuses it.
    assert_eq!(frame_fit((301, 60), size, region), Fit::WrongBuffer);
    // Both wrong: the content decides.
    assert_eq!(frame_fit((1, 1), (1, 1), region), Fit::WrongContent);
}

#[test]
fn a_kept_frame_is_published_only_while_its_epoch_region_and_session_are_current() {
    let region = Region {
        x: 10,
        y: 0,
        w: 300,
        h: 60,
    };
    let held = Held {
        time: 5,
        region,
        size: (300, 60),
        epoch: 3,
    };
    assert!(held_is_current(&held, 3, true, region, false));
    assert!(
        !held_is_current(&held, 4, true, region, false),
        "a pause since: a new epoch"
    );
    assert!(!held_is_current(&held, 3, false, region, false), "parked");
    assert!(
        !held_is_current(&held, 3, true, region, true),
        "resumed: restart pending"
    );
    assert!(
        !held_is_current(&held, 3, true, Region { x: 11, ..region }, false),
        "the glass moved"
    );
    let other = Held {
        size: (301, 60),
        ..held
    };
    assert!(
        !held_is_current(&other, 3, true, region, false),
        "the copy has another size than the region"
    );
}

/// A measurement, not a check (`cargo test -p dbb-win -- --ignored --nocapture start_steps`): what the parts of a
/// capture start cost that need no window, and what a [`FeedKeep`] saves on the next start of the same size.
#[test]
#[ignore = "measurement; needs a DX12 adapter and the desktop compositor"]
fn start_steps_without_a_window() {
    let Ok(gpu) = dbb_glass::Gpu::new(wgpu::Backends::DX12) else {
        eprintln!("no DX12 adapter: skipped");
        return;
    };
    let handles = GpuHandles {
        device: gpu.device.clone(),
    };
    let mut steps = Steps::default();
    let luid = handles.adapter_luid().expect("luid");
    let d3d = steps
        .time("capture device", || D3d::on_adapter(luid))
        .expect("device");
    let first = steps
        .time("shared ring (first)", || {
            SharedRing::new(&handles, &d3d, (1920, 100))
        })
        .expect("ring");
    let second = steps
        .time("shared ring (second)", || {
            SharedRing::new(&handles, &d3d, (1920, 100))
        })
        .expect("ring");
    assert_eq!(first.size(), second.size());
    steps.time("dwm flush", dwm_flush);
    steps.time("dwm flush", dwm_flush);
    eprintln!("start steps: {}", steps.describe());
}

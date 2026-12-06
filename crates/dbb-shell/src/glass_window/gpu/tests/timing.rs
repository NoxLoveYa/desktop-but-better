//! The `DBB_TRACE` frame timing: passes timed one frame late, presents counted, the plan described, and the per-second
//! report names the window (no desktop: a headless device).

use super::*;

/// A window key no real window has.
const KEY: isize = 0x7e57;

#[test]
fn a_timed_window_reports_its_presents_and_pass_times() {
    let Some(mut rig) = rig() else {
        eprintln!("no DX12 adapter: skipped");
        return;
    };
    rig.content.set_piece(0, rect(6.0, 220.0), 16.0);
    assert!(rig.owed());
    let target = rig.gpu.target("timing layer", WINDOW[0], WINDOW[1]);
    let view = target.create_view(&wgpu::TextureViewDescriptor::default());
    let mut timing = Timing::new(&rig.gpu);
    timing.set_window(KEY);
    let mut timed_frames = 0;
    for _ in 0..3 {
        timing.collect(&rig.gpu);
        let mut enc = rig
            .gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        let timed = timing.encode(&rig.scene, &mut enc, &view);
        rig.gpu.queue.submit([enc.finish()]);
        if timed {
            timing.started(&rig.scene);
            timed_frames += 1;
        }
        timing.presented(&rig.scene, [WINDOW[0], WINDOW[1]], false);
        rig.gpu.wait();
    }
    let lines = crate::trace::gpu::report(1);
    let line = lines
        .iter()
        .find(|l| l.contains("0x7e57"))
        .unwrap_or_else(|| panic!("no line for the window: {lines:?}"));
    assert!(line.contains("presents=3"), "{line}");
    assert!(
        line.contains(&format!("canvas {}x{}", WINDOW[0], WINDOW[1])),
        "{line}"
    );
    if rig.gpu.timestamps {
        // Each frame's `collect` files the readback of the one before: two of the three frames are filed.
        assert_eq!(timed_frames, 3);
        assert!(line.contains("timed=2"), "{line}");
        // An overlay-only scene (option B) has one pass: the layer's.
        assert!(line.contains("[target "), "the passes are named: {line}");
    } else {
        assert!(line.contains("timed=0"), "{line}");
    }
    // The report drained the counters: a second one has nothing for this window.
    assert!(!crate::trace::gpu::report(2)
        .iter()
        .any(|l| l.contains("0x7e57")));
    rig.gpu.wait();
    assert_eq!(rig.gpu.error_count(), 0, "wgpu reported errors");
}

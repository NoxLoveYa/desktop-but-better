use super::*;
use windows::Win32::Graphics::Direct3D11::D3D11_SUBRESOURCE_DATA;

fn region() -> Region {
    Region {
        x: 1,
        y: 2,
        w: 3,
        h: 4,
    }
}

fn seen(texels: &[u8]) -> Seen {
    Seen {
        region: region(),
        texels: texels.to_vec(),
    }
}

#[test]
fn the_level_is_the_constant_for_a_bar_and_smaller_for_a_tiny_region() {
    assert_eq!(level_for(822, 111), MIP_LEVEL);
    assert_eq!(level_for(2580, 57), MIP_LEVEL);
    assert_eq!(level_for(8, 8), 3);
    assert_eq!(level_for(4, 100), 2);
    assert_eq!(level_for(1, 1), 0);
    assert_eq!(level_for(0, 0), 0);
}

#[test]
fn the_scratch_texture_is_padded_to_a_multiple_of_the_level_and_the_mip_is_exact() {
    assert_eq!(padded_size(822, 111, 3), (824, 112));
    assert_eq!(padded_size(824, 112, 3), (824, 112));
    assert_eq!(padded_size(2580, 57, 3), (2584, 64));
    assert_eq!(padded_size(5, 7, 0), (5, 7));
    assert_eq!(padded_size(5, 7, 2), (8, 8));
    assert_eq!(mip_size(822, 111, 3), (103, 14));
    assert_eq!(mip_size(2580, 57, 3), (323, 8));
    assert_eq!(mip_size(8, 8, 3), (1, 1));
    assert_eq!(mip_size(5, 7, 2), (2, 2));
}

#[test]
fn a_big_region_is_not_gated() {
    assert!(gateable(2580, 57));
    assert!(gateable(1000, 1000));
    assert!(!gateable(1001, 1000));
    assert!(!gateable(3840, 2160));
    assert!(!gateable(u32::MAX, u32::MAX));
}

#[test]
fn a_frame_is_dropped_only_when_it_shows_the_picture_published_last() {
    let a = seen(&[1, 2, 3, 255]);
    let near = seen(&[1 + TOLERANCE, 2, 3, 255]);
    let far = seen(&[1 + TOLERANCE + 1, 2, 3, 255]);
    let elsewhere = Seen {
        region: Region { x: 9, ..region() },
        texels: a.texels.clone(),
    };
    assert!(gate_drops(Some(&near), Some(&a), false, false));
    assert!(
        !gate_drops(Some(&far), Some(&a), false, false),
        "a visible change is published"
    );
    assert!(
        !gate_drops(Some(&a), Some(&a), true, false),
        "the first frame is never gated"
    );
    assert!(
        !gate_drops(Some(&a), Some(&a), false, true),
        "a tap that wants every frame turns the gate off"
    );
    assert!(
        !gate_drops(Some(&elsewhere), Some(&a), false, false),
        "another region forces a publish"
    );
    assert!(
        !gate_drops(None, Some(&a), false, false),
        "a frame that was not reduced is published"
    );
    assert!(
        !gate_drops(Some(&a), None, false, false),
        "nothing published before: nothing to compare with"
    );
}

#[test]
fn a_frame_inside_the_recheck_interval_after_a_quiet_check_is_not_checked() {
    const MS: i64 = 10_000;
    let r = region();
    let quiet = Some((1_000 * MS, r));
    let skips = |now_ms: i64| skips_probe(quiet, now_ms * MS, r, false, false, 100 * MS);
    assert!(skips(1_000), "the same instant");
    assert!(skips(1_001));
    assert!(skips(1_099), "99 ms after");
    assert!(!skips(1_100), "100 ms after: checked again");
    assert!(!skips(5_000), "long after");
    assert!(!skips(999), "the clock went backwards: checked");
    assert!(
        !skips_probe(None, 1_001 * MS, r, false, false, 100 * MS),
        "no quiet check yet"
    );
}

#[test]
fn the_recheck_never_delays_a_first_frame_a_new_region_a_tap_or_a_zero_interval() {
    const MS: i64 = 10_000;
    let r = region();
    let quiet = Some((1_000 * MS, r));
    let now = 1_010 * MS;
    assert!(skips_probe(quiet, now, r, false, false, 100 * MS));
    assert!(
        !skips_probe(quiet, now, r, true, false, 100 * MS),
        "the first frame after a start or a resume"
    );
    assert!(
        !skips_probe(quiet, now, r, false, true, 100 * MS),
        "a tap wants every frame"
    );
    assert!(
        !skips_probe(quiet, now, Region { x: 9, ..r }, false, false, 100 * MS),
        "a region change"
    );
    assert!(
        !skips_probe(quiet, now, r, false, false, 0),
        "interval 0: every frame is checked"
    );
    assert!(!skips_probe(quiet, now, r, false, false, -5));
}

const MS: i64 = 10_000;

#[test]
fn a_skipped_frame_with_no_successor_is_checked_at_the_deadline() {
    let mut r = Recheck::default();
    // Skipped at 1_040 ms, the quiet spell ends at 1_100 ms: the timer is armed for the 60 ms left.
    assert_eq!(r.on_skip("a", 1_100 * MS, 1_040 * MS), Some(60 * MS));
    assert!(r.is_held());
    assert_eq!(r.on_deadline(1_100 * MS), Due::Check("a"));
    assert!(!r.is_held());
    assert_eq!(
        r.on_deadline(1_101 * MS),
        Due::Nothing,
        "a frame is checked once"
    );
}

#[test]
fn the_newest_skipped_frame_is_the_one_kept_and_the_timer_is_armed_once() {
    let mut r = Recheck::default();
    assert_eq!(r.on_skip("a", 1_100 * MS, 1_010 * MS), Some(90 * MS));
    assert_eq!(
        r.on_skip("b", 1_100 * MS, 1_050 * MS),
        None,
        "already armed"
    );
    assert_eq!(r.on_skip("c", 1_100 * MS, 1_090 * MS), None);
    assert_eq!(r.on_deadline(1_100 * MS + 5), Due::Check("c"));
}

#[test]
fn a_frame_checked_on_its_own_drops_the_kept_one_and_disarms() {
    let mut r = Recheck::default();
    assert_eq!(r.on_skip("a", 1_100 * MS, 1_010 * MS), Some(90 * MS));
    assert!(r.on_frame(), "a timer was armed: disarm it");
    assert!(!r.is_held());
    assert_eq!(
        r.on_deadline(1_100 * MS),
        Due::Nothing,
        "the callback that was on its way finds nothing"
    );
    assert!(!r.on_frame(), "nothing armed, nothing to disarm");
    // The next skip arms again.
    assert_eq!(r.on_skip("b", 1_300 * MS, 1_200 * MS), Some(100 * MS));
}

#[test]
fn an_early_or_stale_callback_waits_for_the_kept_frame_and_never_loses_it() {
    let mut r = Recheck::default();
    assert_eq!(r.on_skip("a", 1_100 * MS, 1_010 * MS), Some(90 * MS));
    assert_eq!(r.on_deadline(1_099 * MS), Due::Wait(MS), "early");
    assert!(r.is_held());
    // A stale callback of an earlier spell meets a frame of a later one.
    r.on_frame();
    assert_eq!(r.on_skip("b", 1_500 * MS, 1_450 * MS), Some(50 * MS));
    assert_eq!(r.on_deadline(1_110 * MS), Due::Wait(390 * MS));
    assert_eq!(r.on_deadline(1_500 * MS), Due::Check("b"));
}

#[test]
fn a_late_frame_is_checked_at_once() {
    let mut r = Recheck::default();
    // The frame arrives after its own deadline passed (a busy handler): the delay is never zero or negative.
    assert_eq!(r.on_skip("a", 1_100 * MS, 1_200 * MS), Some(1));
    assert_eq!(r.on_deadline(1_200 * MS), Due::Check("a"));
}

#[test]
fn the_last_picture_changes_only_when_a_frame_is_published() {
    let (a, b) = (seen(&[1, 2, 3, 255]), seen(&[9, 9, 9, 255]));
    assert_eq!(
        remember(false, Some(b.clone()), Some(a.clone())),
        Some(a.clone()),
        "not published: unchanged"
    );
    assert_eq!(remember(false, None, None), None);
    assert_eq!(
        remember(true, Some(b.clone()), Some(a.clone())),
        Some(b),
        "published: the new one"
    );
    assert_eq!(
        remember(true, None, Some(a)),
        None,
        "published but not reduced: not known any more"
    );
}

#[test]
fn packing_drops_the_row_padding() {
    // Two rows of two texels, 12 bytes apart (4 bytes of padding).
    let data = [
        1, 2, 3, 4, 5, 6, 7, 8, 0xEE, 0xEE, 0xEE, 0xEE, 9, 10, 11, 12, 13, 14, 15, 16, 0xEE, 0xEE,
        0xEE, 0xEE,
    ];
    assert_eq!(
        pack(&data, 12, 2, 2),
        vec![1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16]
    );
}

#[test]
fn equal_texels_and_changes_within_the_tolerance_are_the_same_picture() {
    let a = [10, 20, 30, 255, 200, 100, 50, 255];
    assert!(seen(&a).same_picture(&seen(&a)));
    // Every colour channel off by the tolerance, in both directions; alpha anything.
    let b = [
        10 + TOLERANCE,
        20 - TOLERANCE,
        30 + TOLERANCE,
        0,
        200 - TOLERANCE,
        100,
        50 + TOLERANCE,
        7,
    ];
    assert!(seen(&a).same_picture(&seen(&b)));
    assert!(seen(&b).same_picture(&seen(&a)));
}

#[test]
fn one_channel_past_the_tolerance_is_another_picture() {
    let a = [10, 20, 30, 255, 200, 100, 50, 255];
    let mut b = a;
    b[5] += TOLERANCE + 1;
    assert!(!seen(&a).same_picture(&seen(&b)));
    let mut c = a;
    c[0] -= TOLERANCE + 1;
    assert!(!seen(&a).same_picture(&seen(&c)));
}

#[test]
fn another_region_or_another_size_is_another_picture() {
    let a = [1, 2, 3, 255];
    assert!(!seen(&a).same_picture(&Seen {
        region: Region { x: 9, ..region() },
        texels: a.to_vec()
    }));
    assert!(!seen(&a).same_picture(&seen(&[1, 2, 3, 255, 1, 2, 3, 255])));
}

#[test]
fn a_slow_fade_is_shown_once_it_has_moved_by_more_than_the_tolerance_from_what_was_shown() {
    // The caller keeps the last published picture and compares each frame with it, not with the one before.
    let mut shown = seen(&[100, 100, 100, 255]);
    let mut published = 0;
    for level in 100..=140u8 {
        let frame = seen(&[level, level, level, 255]);
        if !frame.same_picture(&shown) {
            published += 1;
            shown = frame;
        }
    }
    // 40 levels in steps of the tolerance + 1 = 4: 10 frames, never more than TOLERANCE levels off.
    assert_eq!(published, 10);
}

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

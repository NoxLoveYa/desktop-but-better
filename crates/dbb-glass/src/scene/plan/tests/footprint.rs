use super::*;

#[test]
fn footprint_blur_grows_by_pad_plus_two() {
    // `glass_params` has no shadow, so the draw rect below is the 4 px margin one.
    let params = glass_params(2.0);
    let draw = params.draw_rect([300, 200]);
    assert_eq!(draw, rect(246, 176, 108, 48));
    // sigma 2: kernel radius 6, so pad 6 and 8 px of growth.
    assert_eq!(footprint(draw, &params, CANVAS), rect(238, 168, 124, 64));

    // Half-res: the kernel is for sigma 1 in decimated px (radius 4), so pad 4 * 2 = 8.
    let half = GlassParams {
        blur_decimation: 2,
        ..glass_params(2.0)
    };
    assert_eq!(footprint(draw, &half, CANVAS), rect(236, 166, 128, 68));
    // Quarter-res: sigma 0.5 (radius 2), pad 2 * 4 = 8.
    let quarter = GlassParams {
        blur_decimation: 4,
        ..glass_params(2.0)
    };
    assert_eq!(footprint(draw, &quarter, CANVAS), rect(236, 166, 128, 68));
    // sigma 1: 3 -> 2 pairs -> radius 4 -> grow 6.
    let s = glass_params(1.0);
    assert_eq!(footprint(draw, &s, CANVAS), rect(240, 170, 120, 60));
    // sigma 3: 9 -> 5 pairs -> radius 10 -> grow 12.
    let s3 = glass_params(3.0);
    assert_eq!(footprint(draw, &s3, CANVAS), rect(234, 164, 132, 72));
}

#[test]
fn footprint_is_clamped_to_the_canvas() {
    let params = glass_params(2.0);
    // Draw rect touching the top-left corner.
    let draw = params.draw_rect([54, 24]);
    assert_eq!(draw, rect(0, 0, 108, 48));
    assert_eq!(footprint(draw, &params, CANVAS), rect(0, 0, 116, 56));
    // Draw rect touching the bottom-right corner.
    let draw = params.draw_rect([640 - 54, 360 - 24]);
    assert_eq!(draw, rect(532, 312, 108, 48));
    assert_eq!(footprint(draw, &params, CANVAS), rect(524, 304, 116, 56));
}

#[test]
fn footprint_without_blur_is_the_draw_rect_plus_two() {
    // The lens looks inward, so even a strong dispersion does not widen the footprint.
    let params = GlassParams {
        blur_scale: 0.0,
        dispersion: 0.05,
        shadow_opacity: 0.0,
        ..GlassParams::default()
    };
    let draw = params.draw_rect([300, 200]);
    assert_eq!(draw, rect(96, 116, 408, 168));
    assert_eq!(footprint(draw, &params, CANVAS), rect(94, 114, 412, 172));

    // With the default shadow the draw rect carries the margin 18; the footprint follows.
    let params = GlassParams {
        blur_scale: 0.0,
        ..GlassParams::default()
    };
    let draw = params.draw_rect([300, 200]);
    assert_eq!(draw, rect(82, 102, 436, 196));
    assert_eq!(footprint(draw, &params, CANVAS), rect(80, 100, 440, 200));
}

#[test]
fn overlay_glass_reads_nothing_and_is_never_dependent() {
    let params = GlassParams {
        overlay: true,
        ..GlassParams::default()
    };
    let draw = params.draw_rect([300, 200]);
    // No blur chain either, whatever Appearance says.
    assert!(!params.resolve().blurs());
    assert_eq!(footprint(draw, &params, CANVAS).w, 0);
    let overlay = |n: u32, z: i32| {
        let bounds = params.draw_rect([300, 200]);
        PlanItem {
            id: id(n),
            z,
            seq: u64::from(n),
            bounds,
            glass: Some(GlassGeom {
                footprint: footprint(bounds, &params, CANVAS),
                blurred: params.resolve().blurs(),
                reads_backdrop: false,
            }),
        }
    };
    // A quad right under it: a blurred glass would depend on it, the overlay does not.
    let items = [quad(1, -1, rect(280, 180, 40, 40)), overlay(2, 0)];
    for mode in [PlanMode::Composite, layer(true)] {
        let p = plan(CANVAS, mode, &items);
        assert_eq!(p.glass_plan(id(2)).unwrap().source, Source::Backdrop);
        assert_eq!(p.work_region, None);
        assert_eq!(p.pass_count(), 1);
    }
}

#[test]
fn a_glass_that_reads_the_backdrop_is_never_dependent() {
    // A glass under it (z 0) overlaps its footprint: dependent, unless it asks for the plain backdrop.
    let mut above = g(2, 1);
    let items = [g(1, 0), above.clone()];
    for mode in [PlanMode::Composite, layer(true)] {
        assert_eq!(
            plan(CANVAS, mode, &items).glass_plan(id(2)).unwrap().source,
            Source::Composite
        );
    }
    above.glass.as_mut().unwrap().reads_backdrop = true;
    let items = [g(1, 0), above];
    for mode in [PlanMode::Composite, layer(true)] {
        let p = plan(CANVAS, mode, &items);
        assert_eq!(p.glass_plan(id(2)).unwrap().source, Source::Backdrop);
        assert_eq!(p.work_region, None);
        let clear = matches!(mode, PlanMode::Layer { .. });
        // Both blurs first, then one pass; the glass above still blends over the one below.
        assert_eq!(p.steps, vec![blur(1), blur(2), target(clear, &[1, 2])]);
        assert!(!p.glass_plan(id(2)).unwrap().write_target);
    }
}

#[test]
fn footprint_pad_follows_the_resolved_blur() {
    // Default appearance: sigma 3 on a 400x160 glass, full resolution: kernel radius 10,
    // pad 10, footprint grows by 12.
    let params = GlassParams::default();
    let draw = params.draw_rect([300, 200]);
    assert_eq!(footprint(draw, &params, CANVAS), rect(70, 90, 460, 220));
    // Half resolution (pinned): kernel for sigma 1.5 (radius 6 decimated px), pad 12,
    // footprint grows by 14.
    let half = GlassParams {
        blur_decimation: 2,
        ..GlassParams::default()
    };
    assert_eq!(footprint(draw, &half, CANVAS), rect(68, 88, 464, 224));
    // Ultra-clear: sigma 1.5, full resolution: radius 6, pad 6, grows by 8.
    let clear = GlassParams {
        appearance: 0.0,
        ..GlassParams::default()
    };
    assert_eq!(footprint(draw, &clear, CANVAS), rect(74, 94, 452, 212));
}

#[test]
fn footprint_covers_the_full_blur_reach_at_the_tinted_end() {
    // Fully tinted: sigma 40 at eighth resolution is a kernel for sigma 5 (radius 16
    // decimated px), so pad 128 px; the draw rect (436x196) is 4 modulo 8 on both sides, so
    // the chain's region is rounded up by 4: reach 128 + 4 + 1 = 133, and the footprint
    // grows by 134 (not the 30 + 2 that a chain capped at sigma 10 gave).
    let tinted = GlassParams {
        appearance: 1.0,
        ..GlassParams::default()
    };
    let r = tinted.resolve();
    assert_eq!((r.chain_sigma_px(), r.decimation), (40.0, 8));
    assert_eq!(r.blur_reach_px(), 133);
    let canvas = [1000, 800];
    let draw = tinted.draw_rect([500, 400]);
    assert_eq!(draw, rect(282, 302, 436, 196));
    let fp = footprint(draw, &tinted, canvas);
    assert_eq!(fp, rect(148, 168, 704, 464));
    // The footprint holds everything the chain reads: reach beyond the draw rect + 1.
    assert_eq!(
        fp,
        grow(draw, r.blur_reach_px() + 1),
        "footprint = draw rect + reach + 1 px of safety"
    );
    let reads = crate::blur::source_reads(draw, r.chain_sigma_px(), r.decimation);
    assert_eq!(
        intersect(reads, fp),
        Some(reads),
        "the chain reads inside it"
    );
    // A pinned decimation too low for the sigma is clamped to the cap, and the footprint
    // follows the clamped sigma (10 at decimation 1: radius 30).
    let clamped = GlassParams {
        blur_decimation: 1,
        ..tinted
    };
    assert_eq!(clamped.resolve().chain_sigma_px(), 10.0);
    assert_eq!(footprint(draw, &clamped, canvas), rect(250, 270, 500, 260));
}

#[test]
fn footprint_holds_what_the_chain_reads_for_every_decimation_and_size() {
    // Odd glass sizes make the draw rect round up unevenly at every decimation; the
    // footprint (unclamped, on a big canvas) must still hold the chain's reads.
    let big = [4000, 4000];
    for decimation in [1u32, 2, 4, 8] {
        for extra in 0..8 {
            let params = GlassParams {
                size_px: [100.0 + extra as f32, 40.0 + extra as f32],
                shadow_opacity: 0.0,
                ..GlassParams::default()
            }
            .with_blur(2.0 * decimation as f32, decimation);
            let r = params.resolve();
            let draw = params.draw_rect([2000, 2000]);
            let fp = footprint(draw, &params, big);
            let reads = crate::blur::source_reads(draw, r.chain_sigma_px(), r.decimation);
            assert_eq!(
                intersect(reads, fp),
                Some(reads),
                "decimation {decimation} extra {extra}: {reads:?} not in {fp:?}"
            );
        }
    }
}

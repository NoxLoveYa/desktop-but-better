//! Moving and resizing glass (M2 R0): a blurred glass that moves, or resizes within its
//! reserve, rewrites uniforms only: no texture, buffer or bind group is created, and the
//! picture is the one a fresh scene draws at the new place.

use dbb_glass::{GlassItem, ItemKind};

use super::support::*;

/// Composite of one glass item in a fresh scene.
fn fresh(ctx: &Ctx, item: &GlassItem) -> Vec<u8> {
    ctx.composite_of(&[(0, item.clone())])
}

/// `item` at another size with the blur pinned to the same sigma and decimation: the resolved
/// sigma follows the glass size, and a different sigma is a different chain (rebuilt, not
/// retargeted), so an animation that resizes pins it.
fn resized(mut item: GlassItem, size: [f32; 2]) -> GlassItem {
    let decimation = item.params.resolve().decimation;
    item.params.size_px = size;
    item.params = item.params.with_blur(2.0, decimation);
    item
}

#[test]
fn a_move_of_a_blurred_glass_allocates_nothing_and_draws_like_a_fresh_scene() {
    let ctx = Ctx::new();
    // Full and half resolution blur, so the three-pass chain is covered.
    for half_res in [false, true] {
        let first = glass([320, 180], 2.0, half_res);
        let (mut scene, target) = ctx.composite_scene(&ctx.backdrop);
        let id = scene.insert(0, ItemKind::Glass(first.clone()));
        ctx.draw_composite(&mut scene, &ctx.backdrop, &target);
        assert!(
            scene.stats().gpu_objects_created > 0,
            "the first prepare builds the chain"
        );

        // Several moves, in both axes and by one pixel, across the same scene.
        for centre in [[300, 170], [301, 170], [301, 171], [340, 200], [320, 180]] {
            let moved = GlassItem {
                centre,
                ..first.clone()
            };
            scene.set_glass(id, &moved);
            let out = ctx.draw_composite(&mut scene, &ctx.backdrop, &target);
            let stats = scene.stats();
            assert!(stats.replanned, "{centre:?}");
            assert_eq!(
                (
                    stats.textures_created,
                    stats.gpu_objects_created,
                    stats.blur_retargeted
                ),
                (0, 0, 1),
                "half_res {half_res} {centre:?}: a move allocates nothing"
            );
            assert_eq!(
                differing(&out, &fresh(&ctx, &moved)),
                0,
                "half_res {half_res} {centre:?}: a moved glass differs from a fresh one"
            );
        }
    }
    ctx.no_errors();
}

#[test]
fn a_resize_within_the_reserve_allocates_nothing() {
    let ctx = Ctx::new();
    for half_res in [false, true] {
        let small = glass([320, 180], 2.0, half_res);
        let big = resized(small.clone(), [260.0, 140.0]);
        let (mut scene, target) = ctx.composite_scene(&ctx.backdrop);
        let id = scene.insert(0, ItemKind::Glass(small.clone()));
        let rect = big.draw_rect();
        scene.reserve_glass(id, [rect.w, rect.h]);
        ctx.draw_composite(&mut scene, &ctx.backdrop, &target);

        // A magnification-like sequence: grow, move while grown, shrink.
        for (centre, size) in [
            ([320, 180], [230.0, 120.0]),
            ([330, 185], [260.0, 140.0]),
            ([340, 190], [215.0, 111.0]),
            ([320, 180], [200.0, 100.0]),
        ] {
            let next = resized(
                GlassItem {
                    centre,
                    ..small.clone()
                },
                size,
            );
            scene.set_glass(id, &next);
            let out = ctx.draw_composite(&mut scene, &ctx.backdrop, &target);
            let stats = scene.stats();
            assert_eq!(
                (
                    stats.textures_created,
                    stats.gpu_objects_created,
                    stats.blur_retargeted
                ),
                (0, 0, 1),
                "half_res {half_res} {size:?}: a resize within the reserve allocates nothing"
            );
            // The resized chain's uvs round differently in the last bit: a level at most.
            let expected = fresh(&ctx, &next);
            assert!(
                max_diff(&out, &expected) <= 1,
                "half_res {half_res} {size:?}: {} bytes differ, by up to {}",
                differing(&out, &expected),
                max_diff(&out, &expected)
            );
        }
    }
    ctx.no_errors();
}

#[test]
fn a_resize_beyond_the_reserve_reallocates_once() {
    let ctx = Ctx::new();
    let small = glass([320, 180], 2.0, false);
    let (mut scene, target) = ctx.composite_scene(&ctx.backdrop);
    let id = scene.insert(0, ItemKind::Glass(small.clone()));
    ctx.draw_composite(&mut scene, &ctx.backdrop, &target);

    // Larger than the chain was built for: one new chain, two textures.
    let big = resized(small.clone(), [280.0, 150.0]);
    scene.set_glass(id, &big);
    let out = ctx.draw_composite(&mut scene, &ctx.backdrop, &target);
    assert_eq!(scene.stats().textures_created, 2);
    assert_eq!(scene.stats().blur_retargeted, 0);
    assert_eq!(differing(&out, &fresh(&ctx, &big)), 0);

    // Back and forth inside the grown reserve: nothing more, whatever the size.
    for size in [[200.0, 100.0], [280.0, 150.0], [240.0, 130.0]] {
        let next = resized(small.clone(), size);
        scene.set_glass(id, &next);
        ctx.draw_composite(&mut scene, &ctx.backdrop, &target);
        let stats = scene.stats();
        assert_eq!(
            (stats.textures_created, stats.gpu_objects_created),
            (0, 0),
            "{size:?}"
        );
    }

    // A reserve asked for ahead of time reallocates at the next prepare, once.
    let largest = resized(small, [380.0, 220.0]);
    let rect = largest.draw_rect();
    scene.reserve_glass(id, [rect.w, rect.h]);
    ctx.draw_composite(&mut scene, &ctx.backdrop, &target);
    assert_eq!(scene.stats().textures_created, 2);
    scene.set_glass(id, &largest);
    ctx.draw_composite(&mut scene, &ctx.backdrop, &target);
    assert_eq!(scene.stats().gpu_objects_created, 0);
    ctx.no_errors();
}

#[test]
fn a_blur_change_still_rebuilds_the_chain() {
    let ctx = Ctx::new();
    let first = glass([320, 180], 2.0, false);
    let (mut scene, target) = ctx.composite_scene(&ctx.backdrop);
    let id = scene.insert(0, ItemKind::Glass(first));
    ctx.draw_composite(&mut scene, &ctx.backdrop, &target);

    // A new sigma (and a move with it) is a different chain: built again, not retargeted.
    let blurrier = glass([300, 170], 4.0, false);
    scene.set_glass(id, &blurrier);
    let out = ctx.draw_composite(&mut scene, &ctx.backdrop, &target);
    assert_eq!(scene.stats().textures_created, 2);
    assert_eq!(scene.stats().blur_retargeted, 0);
    assert_eq!(differing(&out, &fresh(&ctx, &blurrier)), 0);
    ctx.no_errors();
}

#[test]
fn a_reserve_beyond_the_canvas_is_clamped_to_it() {
    let ctx = Ctx::new();
    let first = glass([320, 180], 2.0, false);
    let (mut scene, target) = ctx.composite_scene(&ctx.backdrop);
    let id = scene.insert(0, ItemKind::Glass(first));
    // Far larger than any texture the device can make: without the clamp the chain would ask for it.
    scene.reserve_glass(id, [1_000_000, 1_000_000]);
    ctx.draw_composite(&mut scene, &ctx.backdrop, &target);
    assert_eq!(scene.stats().textures_created, 2);
    ctx.no_errors();
}

#[test]
fn a_glass_without_blur_moves_without_a_chain() {
    let ctx = Ctx::new();
    let first = glass([320, 180], 0.0, false);
    let (mut scene, target) = ctx.composite_scene(&ctx.backdrop);
    let id = scene.insert(0, ItemKind::Glass(first.clone()));
    ctx.draw_composite(&mut scene, &ctx.backdrop, &target);
    for centre in [[300, 170], [310, 175]] {
        scene.set_glass(
            id,
            &GlassItem {
                centre,
                ..first.clone()
            },
        );
        ctx.draw_composite(&mut scene, &ctx.backdrop, &target);
        let stats = scene.stats();
        assert_eq!(
            (stats.textures_created, stats.blur_retargeted),
            (0, 0),
            "{centre:?}: no chain to move, and none is counted"
        );
    }
    ctx.no_errors();
}

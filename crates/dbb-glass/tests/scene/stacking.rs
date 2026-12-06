use dbb_glass::ItemKind;

use super::support::*;

// ---------------------------------------------------------------------------------------
// Test 14: glass over glass
// ---------------------------------------------------------------------------------------

#[test]
fn glass_over_glass_composite_equals_stacked_renderers() {
    let ctx = Ctx::new();
    let [g1, g2] = pair();
    let reference = ctx.stacked_reference(&[g1.clone(), g2.clone()]);

    let (mut scene, target) = ctx.composite_scene(&ctx.backdrop);
    scene.insert(0, ItemKind::Glass(g1.clone()));
    scene.insert(1, ItemKind::Glass(g2.clone()));
    let out = ctx.draw_composite(&mut scene, &ctx.backdrop, &target);
    assert_eq!(differing(&out, &reference), 0);
    assert_eq!(scene.stats().dependent_glass, 1);
    assert_eq!(scene.stats().passes, 6);

    // The test can fail: the upper glass drawn from the plain backdrop is a different image.
    let wrong = ctx.single_composite(&ctx.backdrop, &g2);
    let lower = ctx.single_composite(&ctx.backdrop, &g1);
    // The upper glass as it looks on the plain backdrop, laid over the lower glass' image.
    let (layer_pixels, rect) = ctx.single_layer(&g2);
    let mixed = over_on_cpu(&layer_pixels, &lower, W, rect);
    assert!(differing(&mixed, &reference) > 0);
    assert!(differing(&wrong, &reference) > 0);
    ctx.no_errors();
}

#[test]
fn set_z_reverses_the_stack_and_equal_z_keeps_insertion_order() {
    let ctx = Ctx::new();
    let [g1, g2] = pair();
    let (mut scene, target) = ctx.composite_scene(&ctx.backdrop);
    let a = scene.insert(0, ItemKind::Glass(g1.clone()));
    scene.insert(1, ItemKind::Glass(g2.clone()));

    // a above b.
    scene.set_z(a, 2);
    let out = ctx.draw_composite(&mut scene, &ctx.backdrop, &target);
    let reference = ctx.stacked_reference(&[g2.clone(), g1.clone()]);
    assert_eq!(differing(&out, &reference), 0, "a above b");

    // Equal z: insertion order, a below b, whichever z.
    scene.set_z(a, 1);
    let out = ctx.draw_composite(&mut scene, &ctx.backdrop, &target);
    let reference = ctx.stacked_reference(&[g1, g2]);
    assert_eq!(differing(&out, &reference), 0, "equal z");
    ctx.no_errors();
}

#[test]
fn a_glass_that_reads_the_backdrop_is_not_dependent_and_costs_no_extra_pass() {
    let ctx = Ctx::new();
    let [g1, g2] = pair();
    let (mut scene, target) = ctx.composite_scene(&ctx.backdrop);
    scene.insert(0, ItemKind::Glass(g1));
    let upper = scene.insert(1, ItemKind::Glass(g2));
    ctx.draw_composite(&mut scene, &ctx.backdrop, &target);
    assert_eq!(
        (scene.stats().dependent_glass, scene.stats().passes),
        (1, 6)
    );

    scene.set_reads_backdrop(upper, true);
    ctx.draw_composite(&mut scene, &ctx.backdrop, &target);
    // Two independent blurs (two passes each) and one target pass.
    assert_eq!(
        (scene.stats().dependent_glass, scene.stats().passes),
        (0, 5)
    );

    scene.set_reads_backdrop(upper, false);
    ctx.draw_composite(&mut scene, &ctx.backdrop, &target);
    assert_eq!(
        (scene.stats().dependent_glass, scene.stats().passes),
        (1, 6)
    );
    ctx.no_errors();
}

#[test]
fn hidden_and_removed_items_draw_nothing_and_cause_no_dependency() {
    let ctx = Ctx::new();
    let [g1, g2] = pair();
    let alone = ctx.composite_of(&[(0, g1.clone())]);

    let (mut scene, target) = ctx.composite_scene(&ctx.backdrop);
    scene.insert(0, ItemKind::Glass(g1.clone()));
    let upper = scene.insert(1, ItemKind::Glass(g2.clone()));
    scene.set_visible(upper, false);
    let out = ctx.draw_composite(&mut scene, &ctx.backdrop, &target);
    assert_eq!(differing(&out, &alone), 0, "hidden");
    assert_eq!(scene.stats().dependent_glass, 0);

    scene.set_visible(upper, true);
    let both = ctx.draw_composite(&mut scene, &ctx.backdrop, &target);
    assert!(differing(&both, &alone) > 0);
    assert_eq!(scene.stats().dependent_glass, 1);

    scene.remove(upper);
    let out = ctx.draw_composite(&mut scene, &ctx.backdrop, &target);
    assert_eq!(differing(&out, &alone), 0, "removed");
    ctx.no_errors();
}

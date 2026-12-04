use dbb_glass::layers::{ItemKind, Scene, SceneError, SceneOutput};

use super::support::*;

// ---------------------------------------------------------------------------------------
// Test 19: errors
// ---------------------------------------------------------------------------------------

#[test]
fn glass_outside_the_canvas_is_an_error_and_not_a_wgpu_failure() {
    let ctx = Ctx::new();
    let mut scene = ctx.layer_scene(&ctx.backdrop, [0, 0], [W, H]);
    let id = scene.insert(0, ItemKind::Glass(glass([320, 180], 2.0, false)));
    assert!(scene.prepare(&ctx.gpu).unwrap());

    for centre in [
        [50, 180],
        [W as i32 - 50, 180],
        [320, 20],
        [320, H as i32 - 20],
    ] {
        scene.set_glass(id, &glass(centre, 2.0, false));
        assert_eq!(
            scene.prepare(&ctx.gpu),
            Err(SceneError::GlassOutsideCanvas { id }),
            "centre {centre:?}"
        );
        // It stays an error until the cause is fixed.
        assert!(scene.prepare(&ctx.gpu).is_err());
    }

    // Hidden, it does not count; fixed, it draws.
    scene.set_visible(id, false);
    assert!(scene.prepare(&ctx.gpu).unwrap());
    scene.set_visible(id, true);
    assert!(scene.prepare(&ctx.gpu).is_err());
    scene.set_glass(id, &glass([320, 180], 2.0, false));
    assert!(scene.prepare(&ctx.gpu).unwrap());
    let out = ctx.draw_layer(&mut scene, [W, H]);
    assert!(layer_stats(&out).opaque > 0);

    // Empty glass.
    let mut empty = glass([320, 180], 2.0, false);
    empty.params.size_px = [0.0, 0.0];
    empty.params.margin_px = 0;
    scene.set_glass(id, &empty);
    assert_eq!(scene.prepare(&ctx.gpu), Err(SceneError::GlassEmpty { id }));
    ctx.no_errors();
}

#[test]
fn a_composite_target_of_the_wrong_size_is_an_error() {
    let ctx = Ctx::new();
    let small = ctx.gpu.target("small", W / 2, H / 2);
    let mut scene = Scene::new(
        &ctx.gpu,
        &ctx.pipelines,
        &ctx.backdrop,
        SceneOutput::Composite { target: small },
    );
    scene.insert(0, ItemKind::Glass(glass([320, 180], 2.0, false)));
    assert!(matches!(
        scene.prepare(&ctx.gpu),
        Err(SceneError::BadCompositeTarget(_))
    ));
    ctx.no_errors();
}

#[test]
fn an_empty_layer_scene_clears_the_target() {
    let ctx = Ctx::new();
    let mut scene = ctx.layer_scene(&ctx.backdrop, [0, 0], [64, 64]);
    let out = ctx.draw_layer(&mut scene, [64, 64]);
    assert!(out.iter().all(|&b| b == 0));
    ctx.no_errors();
}

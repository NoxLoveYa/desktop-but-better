use dbb_glass::{ItemKind, SceneOutput};

use super::support::*;

// ---------------------------------------------------------------------------------------
// Test 18: events
// ---------------------------------------------------------------------------------------

#[test]
fn nothing_happens_when_nothing_changed() {
    let ctx = Ctx::new();
    let mut scene = ctx.layer_scene(&ctx.backdrop, [0, 0], [W, H]);
    let id = scene.insert(0, ItemKind::Glass(glass([320, 180], 2.0, false)));

    assert!(scene.prepare(&ctx.gpu).unwrap());
    let first = scene.stats();
    assert!(first.replanned);
    assert_eq!(first.textures_created, 2, "one blur chain");
    assert_eq!(first.buffers_written, 1);
    assert!(!first.work_allocated);

    // Nothing changed: no frame, no work.
    assert!(!scene.prepare(&ctx.gpu).unwrap());
    let idle = scene.stats();
    assert!(!idle.replanned);
    assert_eq!((idle.buffers_written, idle.textures_created), (0, 0));

    // Setters with equal values change nothing.
    let same = glass([320, 180], 2.0, false);
    scene.set_glass(id, &same);
    scene.set_z(id, 0);
    scene.set_visible(id, true);
    assert!(!scene.prepare(&ctx.gpu).unwrap());

    // The backdrop pixels changed: a frame, and nothing else.
    scene.backdrop_changed();
    assert!(scene.prepare(&ctx.gpu).unwrap());
    let stats = scene.stats();
    assert!(!stats.replanned);
    assert_eq!((stats.buffers_written, stats.textures_created), (0, 0));

    // A look value: the uniforms only.
    let mut look = same.clone();
    look.params.fresnel += 0.05;
    look.params.rim_peak += 0.05;
    scene.set_glass(id, &look);
    assert!(scene.prepare(&ctx.gpu).unwrap());
    let stats = scene.stats();
    assert!(!stats.replanned);
    assert_eq!((stats.buffers_written, stats.textures_created), (1, 0));
    assert!(!scene.prepare(&ctx.gpu).unwrap());

    // A move re-plans, and moves the blur chain in place: no texture, buffer or bind group
    // is created; the glass uniform and the two blur uniforms are written.
    let mut moved = look.clone();
    moved.centre = [300, 170];
    scene.set_glass(id, &moved);
    assert!(scene.prepare(&ctx.gpu).unwrap());
    let stats = scene.stats();
    assert!(stats.replanned);
    assert_eq!(stats.textures_created, 0);
    assert_eq!(stats.gpu_objects_created, 0);
    assert_eq!(stats.blur_retargeted, 1);
    assert_eq!(stats.buffers_written, 3);
    assert!(!stats.work_allocated);
    ctx.no_errors();
}

#[test]
fn a_dependency_allocates_the_work_texture_once() {
    let ctx = Ctx::new();
    let mut scene = ctx.layer_scene(&ctx.backdrop, [0, 0], [W, H]);
    let a = scene.insert(0, ItemKind::Glass(glass([260, 180], 2.0, false)));
    let far = glass([520, 90], 2.0, false);
    let near = glass([380, 200], 2.0, false);
    let b = scene.insert(1, ItemKind::Glass(far.clone()));
    assert!(scene.prepare(&ctx.gpu).unwrap());
    assert!(!scene.stats().work_allocated, "no dependency yet");
    assert_eq!(scene.stats().dependent_glass, 0);

    // Moving the upper glass over the lower one creates a dependency: W is allocated.
    scene.set_glass(b, &near);
    assert!(scene.prepare(&ctx.gpu).unwrap());
    let stats = scene.stats();
    assert!(stats.work_allocated);
    assert_eq!(stats.dependent_glass, 1);
    assert!(stats.work_region.is_some());

    // Away and back: W is reused (the blur chain of the glass is rebuilt, W is not).
    scene.set_glass(b, &far);
    assert!(scene.prepare(&ctx.gpu).unwrap());
    assert_eq!(scene.stats().dependent_glass, 0);
    assert_eq!(scene.stats().work_region, None);
    scene.set_glass(b, &near);
    assert!(scene.prepare(&ctx.gpu).unwrap());
    assert!(!scene.stats().work_allocated, "W is kept");
    assert_eq!(scene.stats().dependent_glass, 1);

    // Reordering and hiding keep W as well.
    scene.set_z(a, 3);
    assert!(scene.prepare(&ctx.gpu).unwrap());
    assert!(!scene.stats().work_allocated);
    scene.set_visible(b, false);
    assert!(scene.prepare(&ctx.gpu).unwrap());
    assert_eq!(scene.stats().dependent_glass, 0);
    scene.set_visible(b, true);
    assert!(scene.prepare(&ctx.gpu).unwrap());
    assert!(!scene.stats().work_allocated);
    assert_eq!(scene.stats().dependent_glass, 1);

    // The picture after all that is the one a fresh scene draws.
    let out = ctx.draw_layer(&mut scene, [W, H]);
    let fresh = ctx.layer_of(&[(3, glass([260, 180], 2.0, false)), (1, near)]);
    assert_eq!(differing(&out, &fresh), 0);
    ctx.no_errors();
}

#[test]
fn the_passes_follow_the_plan() {
    let ctx = Ctx::new();
    let [g1, g2] = pair();

    let (mut scene, _) = ctx.composite_scene(&ctx.backdrop);
    scene.insert(0, ItemKind::Glass(g1.clone()));
    scene.insert(1, ItemKind::Glass(g2.clone()));
    scene.prepare(&ctx.gpu).unwrap();
    assert_eq!(
        scene.passes(),
        [
            "blur H #0",
            "blur V #0",
            "target",
            "blur H #1",
            "blur V #1",
            "target"
        ]
    );

    let mut scene = ctx.layer_scene(&ctx.backdrop, [0, 0], [W, H]);
    scene.insert(0, ItemKind::Glass(g1));
    scene.insert(1, ItemKind::Glass(g2));
    scene.prepare(&ctx.gpu).unwrap();
    assert_eq!(
        scene.passes(),
        [
            "blur H #0",
            "blur V #0",
            "work",
            "blur H #1",
            "blur V #1",
            "target"
        ]
    );
    assert_eq!(scene.stats().passes as usize, scene.passes().len());
    ctx.no_errors();
}

#[test]
fn switching_the_output_redraws_correctly() {
    let ctx = Ctx::new();
    let [g1, g2] = pair();
    let (mut scene, target) = ctx.composite_scene(&ctx.backdrop);
    scene.insert(0, ItemKind::Glass(g1.clone()));
    scene.insert(1, ItemKind::Glass(g2.clone()));
    let composite = ctx.draw_composite(&mut scene, &ctx.backdrop, &target);

    scene.set_output(SceneOutput::Layer {
        origin: [0, 0],
        size: [W, H],
        clear: wgpu::Color::TRANSPARENT,
    });
    let layer = ctx.draw_layer(&mut scene, [W, H]);
    assert_eq!(
        differing(&layer, &ctx.layer_of(&[(0, g1.clone()), (1, g2.clone())])),
        0
    );

    scene.set_output(SceneOutput::Composite {
        target: target.clone(),
    });
    let back = ctx.draw_composite(&mut scene, &ctx.backdrop, &target);
    assert_eq!(differing(&back, &composite), 0);

    // An opaque clear colour: nothing is written as-is, the layer is a src-over of glass
    // on that colour.
    scene.set_output(SceneOutput::Layer {
        origin: [0, 0],
        size: [W, H],
        clear: wgpu::Color {
            r: 0.0,
            g: 0.0,
            b: 0.0,
            a: 1.0,
        },
    });
    let opaque = ctx.draw_layer(&mut scene, [W, H]);
    assert!(opaque.as_chunks::<4>().0.iter().all(|p| p[3] == 255));
    ctx.no_errors();
}

use std::sync::{Arc, Mutex};

use dbb_glass::{
    content::{quad_bounds, ContentPipeline, QuadBinding, QuadParams, View, ViewBinding},
    gpu::{Gpu, Rect},
    layers::{CustomPaint, Fill, ItemKind, PaintView, Scene},
};

use super::support::*;

// ---------------------------------------------------------------------------------------
// The CustomPaint hook
// ---------------------------------------------------------------------------------------

type PaintLog = Arc<Mutex<Vec<Vec<PaintView>>>>;

/// A solid rect painted through the hook with the content pipeline: what a `Quad` does.
struct SolidRect {
    content: ContentPipeline,
    rect: Arc<Mutex<[f32; 4]>>,
    colour: [f32; 4],
    log: PaintLog,
    quad: Option<QuadBinding>,
    views: Vec<(ViewBinding, Rect)>,
}

impl SolidRect {
    fn new(ctx: &Ctx, rect: Arc<Mutex<[f32; 4]>>, colour: [f32; 4], log: PaintLog) -> Self {
        Self {
            content: ContentPipeline::new(&ctx.gpu.device, &ctx.gpu.queue),
            rect,
            colour,
            log,
            quad: None,
            views: Vec::new(),
        }
    }
}

impl CustomPaint for SolidRect {
    fn bounds(&self) -> Rect {
        quad_bounds(*self.rect.lock().unwrap())
    }

    fn prepare(&mut self, gpu: &Gpu, views: &[PaintView]) -> bool {
        self.log.lock().unwrap().push(views.to_vec());
        let quad = self.content.quad_binding(&gpu.device, None);
        quad.write(
            &gpu.queue,
            &QuadParams {
                rect: *self.rect.lock().unwrap(),
                corner_radius_px: 0.0,
                fill: Fill::Solid(self.colour),
                opacity: 1.0,
            },
        );
        self.quad = Some(quad);
        self.views = views
            .iter()
            .map(|v| {
                let view = View {
                    origin: v.origin,
                    size: v.size,
                };
                (
                    ViewBinding::new(&self.content, &gpu.device, view),
                    v.scissor,
                )
            })
            .collect();
        true
    }

    fn paint(&self, pass: &mut wgpu::RenderPass<'_>, view_index: usize) {
        let (view, scissor) = &self.views[view_index];
        if let Some(quad) = &self.quad {
            self.content.draw(pass, view, quad, *scissor);
        }
    }
}

const CUSTOM_RECT: [f32; 4] = [232.5, 150.25, 40.0, 40.0];
const CUSTOM_COLOUR: [f32; 4] = [1.0, 0.5, 0.0, 0.8];

fn equivalent_quad(rect: [f32; 4]) -> QuadSpec {
    flat(rect, CUSTOM_COLOUR)
}

#[test]
fn custom_item_gives_the_pixels_of_the_equivalent_quad() {
    let ctx = Ctx::new();
    let g = glass([320, 180], 2.0, false);
    for z in [1, -1] {
        let layout = Layout::default()
            .with_glass(0, g.clone())
            .with_quad(z, equivalent_quad(CUSTOM_RECT));
        let make = |scene: &mut Scene, log: &PaintLog| {
            scene.insert(0, ItemKind::Glass(g.clone()));
            let rect = Arc::new(Mutex::new(CUSTOM_RECT));
            scene.insert(
                z,
                ItemKind::Custom(Box::new(SolidRect::new(
                    &ctx,
                    rect,
                    CUSTOM_COLOUR,
                    log.clone(),
                ))),
            );
        };

        let log = PaintLog::default();
        let (mut scene, target) = ctx.composite_scene(&ctx.backdrop);
        make(&mut scene, &log);
        let out = ctx.draw_composite(&mut scene, &ctx.backdrop, &target);
        assert_eq!(
            differing(&out, &ctx.composite_layout(&layout)),
            0,
            "composite, z {z}"
        );
        assert!(log.lock().unwrap().iter().all(|views| views.len() == 1));

        let log = PaintLog::default();
        let mut scene = ctx.layer_scene(&ctx.backdrop, [0, 0], [W, H]);
        make(&mut scene, &log);
        let out = ctx.draw_layer(&mut scene, [W, H]);
        assert_eq!(
            differing(&out, &ctx.layer_layout(&layout)),
            0,
            "layer, z {z}"
        );

        // Below the dependent glass the item is also painted into W, clipped to D.
        let views = log.lock().unwrap().last().cloned().unwrap();
        let bounds = quad_bounds(CUSTOM_RECT);
        assert_eq!(views[0].scissor, bounds);
        if z < 0 {
            assert_eq!(views.len(), 2, "target and work");
            assert_eq!(views[1].origin, [0, 0]);
            assert_eq!(views[1].size, [W, H]);
            assert_eq!(views[1].scissor, bounds);
        } else {
            assert_eq!(views.len(), 1);
        }
        ctx.no_errors();
    }
}

#[test]
fn custom_items_are_prepared_when_a_frame_is_drawn() {
    let ctx = Ctx::new();
    let g = glass([320, 180], 2.0, false);
    let log = PaintLog::default();
    let rect = Arc::new(Mutex::new(CUSTOM_RECT));
    let mut scene = ctx.layer_scene(&ctx.backdrop, [0, 0], [W, H]);
    scene.insert(0, ItemKind::Glass(g.clone()));
    let id = scene.insert(
        1,
        ItemKind::Custom(Box::new(SolidRect::new(
            &ctx,
            rect.clone(),
            CUSTOM_COLOUR,
            log.clone(),
        ))),
    );
    let calls = || log.lock().unwrap().len();

    assert!(scene.prepare(&ctx.gpu).unwrap());
    assert_eq!((calls(), scene.stats().custom_updated), (1, 1));
    // Nothing changed: no frame, no call.
    assert!(!scene.prepare(&ctx.gpu).unwrap());
    assert_eq!(calls(), 1);

    // invalidate marks the frame; the bounds are the same, so no re-plan.
    scene.invalidate(id);
    assert!(scene.prepare(&ctx.gpu).unwrap());
    assert!(!scene.stats().replanned);
    assert_eq!(calls(), 2);

    // A new backdrop frame redraws everything, so the item is prepared again.
    scene.backdrop_changed();
    assert!(scene.prepare(&ctx.gpu).unwrap());
    assert_eq!(calls(), 3);

    // New bounds: invalidate re-plans, and the picture is the quad's at the new rect.
    let moved = [300.0, 140.0, 30.0, 50.0];
    *rect.lock().unwrap() = moved;
    scene.invalidate(id);
    assert!(scene.prepare(&ctx.gpu).unwrap());
    assert!(scene.stats().replanned);
    assert_eq!(calls(), 4);
    let out = ctx.draw_layer(&mut scene, [W, H]);
    let expected = ctx.layer_layout(
        &Layout::default()
            .with_glass(0, g.clone())
            .with_quad(1, equivalent_quad(moved)),
    );
    assert_eq!(differing(&out, &expected), 0);

    // Hidden: not prepared, not drawn.
    scene.set_visible(id, false);
    assert!(scene.prepare(&ctx.gpu).unwrap());
    assert_eq!(calls(), 4);
    let out = ctx.draw_layer(&mut scene, [W, H]);
    assert_eq!(differing(&out, &ctx.layer_of(&[(0, g)])), 0);
    ctx.no_errors();
}

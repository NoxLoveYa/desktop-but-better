//! The glass layer on a headless device (no window, no desktop): when it is redrawn, and that a card cut by the window
//! edge is shaded as the whole card is. Skipped when there is no DX12 adapter.

use dbb_glass::{wgpu, Gpu, FORMAT};
use egui::{pos2, CornerRadius, Rect};

use super::*;
use crate::ui::skin::{Plate, Role};

fn dark() -> Look {
    Look {
        appearance: 0.5,
        light: false,
        edge_dark: 0.5,
        blur: 1.0,
        refraction: 1.0,
    }
}

fn card(x: f32, y: f32, w: f32, h: f32) -> Plate {
    Plate {
        rect: Rect::from_min_size(pos2(x, y), egui::vec2(w, h)),
        radius: CornerRadius::same(12),
        role: Role::Card,
    }
}

struct Rig {
    gpu: Gpu,
    renderer: egui_wgpu::Renderer,
    layer: GlassLayer,
    size: [u32; 2],
}

fn rig(size: [u32; 2]) -> Option<Rig> {
    let gpu = Gpu::new(wgpu::Backends::DX12).ok()?;
    let mut renderer =
        egui_wgpu::Renderer::new(&gpu.device, FORMAT, egui_wgpu::RendererOptions::default());
    let layer = GlassLayer::new(&gpu, &mut renderer, size, 1.0);
    Some(Rig {
        gpu,
        renderer,
        layer,
        size,
    })
}

impl Rig {
    /// Syncs to `plates`; the result says whether the scene was touched and whether passes were recorded.
    fn frame(&mut self, plates: &[Plate], look: &Look) -> (bool, bool) {
        let pieces = pieces::pieces(plates, 1.0, self.size);
        let synced = self
            .layer
            .sync(&self.gpu, &mut self.renderer, &pieces, look, self.size, 1.0);
        let drawn = self
            .layer
            .draw(&self.gpu)
            .expect("the scene accepts the pieces");
        (synced, drawn)
    }

    fn resize(&mut self, size: [u32; 2]) {
        self.size = size;
    }
}

#[test]
fn the_layer_is_redrawn_only_when_the_plates_the_look_or_the_size_change() {
    let Some(mut rig) = rig([400, 300]) else {
        return;
    };
    let plates = [card(40.0, 60.0, 320.0, 120.0)];
    // The first frame draws (the empty layer included: it is cleared).
    assert_eq!(rig.frame(&plates, &dark()), (true, true));
    // The same plates: nothing is touched, nothing is recorded, however many frames egui runs.
    for _ in 0..3 {
        assert_eq!(rig.frame(&plates, &dark()), (false, false));
    }
    // A card moved (scrolled), a card added, a card removed.
    assert_eq!(
        rig.frame(&[card(40.0, 61.0, 320.0, 120.0)], &dark()),
        (true, true)
    );
    let two = [
        card(40.0, 61.0, 320.0, 120.0),
        card(40.0, 200.0, 320.0, 60.0),
    ];
    assert_eq!(rig.frame(&two, &dark()), (true, true));
    assert_eq!(rig.frame(&two, &dark()), (false, false));
    assert_eq!(rig.frame(&two[..1], &dark()), (true, true));
    // The look: another scheme.
    let light = Look {
        light: true,
        ..dark()
    };
    assert_eq!(rig.frame(&two[..1], &light), (true, true));
    assert_eq!(rig.frame(&two[..1], &light), (false, false));
    // The size: new textures, everything drawn again.
    rig.resize([420, 300]);
    assert_eq!(rig.frame(&two[..1], &light), (true, true));
    assert_eq!(rig.frame(&two[..1], &light), (false, false));
    rig.gpu.wait();
    assert_eq!(rig.gpu.error_count(), 0, "wgpu reported errors");
}

#[test]
fn a_card_with_no_glass_leaves_the_layer_transparent() {
    let Some(mut rig) = rig([200, 120]) else {
        return;
    };
    rig.frame(&[card(20.0, 20.0, 100.0, 60.0)], &dark());
    let drawn = rig.layer.read(&rig.gpu);
    assert!(drawn.chunks(4).any(|p| p[3] > 0), "the card has an edge");
    // Every plate gone: the layer is cleared, not left with the last card.
    rig.frame(&[], &dark());
    assert!(rig.layer.read(&rig.gpu).iter().all(|&b| b == 0));
}

/// The largest difference, in levels, between the rows the small window shows of a card that starts at `y0` in it, and the
/// same rows of the whole card in the tall window (where the card starts at `TALL_TOP`, far from every edge).
fn cut_difference(small: &mut Rig, tall: &mut Rig, y0: f32) -> u8 {
    const TALL_TOP: f32 = 100.0;
    const CARD: (f32, f32, f32) = (40.0, 320.0, 800.0);
    small.frame(&[card(CARD.0, y0, CARD.1, CARD.2)], &dark());
    tall.frame(&[card(CARD.0, TALL_TOP, CARD.1, CARD.2)], &dark());
    let (a, b) = (small.layer.read(&small.gpu), tall.layer.read(&tall.gpu));
    let row = small.size[0] as usize * 4;
    let first = (TALL_TOP - y0) as usize * row;
    let shown = &b[first..first + small.size[1] as usize * row];
    assert_eq!(a.len(), shown.len());
    assert!(a.chunks(4).any(|p| p[3] > 0), "y0 {y0}: something is drawn");
    a.iter()
        .zip(shown)
        .map(|(x, y)| x.abs_diff(*y))
        .max()
        .unwrap()
}

/// The cut rule (`docs/settings-glass.md` 4.3 [U]): a card that leaves the window is cut to the window grown by the trim,
/// and its shading must be the shading of the whole card. The reference is the same card in a window tall enough to hold
/// it, cropped to the rows the small window shows. The window is shorter than the card is wide, so the cut changes the
/// shorter side (and with it every size-relative number) unless the rule pins them.
#[test]
fn a_cut_card_is_shaded_like_the_whole_card() {
    let (Some(mut small), Some(mut tall)) = (rig([400, 200]), rig([400, 1400])) else {
        return;
    };
    // Cut at the top, at the bottom, and at both.
    for y0 in [-500.0, 100.0, -100.0, 20.0] {
        let worst = cut_difference(&mut small, &mut tall, y0);
        assert!(
            worst <= 1,
            "the card at y {y0} differs from the whole card by up to {worst} levels"
        );
    }
}

/// What egui paints for the layer's shape is the layer: the premultiplied pixels pass through egui's shader unchanged
/// (a framebuffer that is not sRGB, a texture it does not decode, nearest filtering, a quad on whole pixels).
#[test]
fn egui_shows_the_layer_unchanged() {
    use egui::epaint::ClippedShape;
    use egui::{Color32, Shape};

    let Some(mut rig) = rig([200, 120]) else {
        return;
    };
    rig.frame(
        &[card(20.0, 20.0, 100.0, 60.0), card(130.0, 30.0, 60.0, 80.0)],
        &dark(),
    );
    let want = rig.layer.read(&rig.gpu);
    assert!(
        want.chunks(4).any(|p| p[3] > 0 && p[3] < 255),
        "soft edges to carry through"
    );

    let screen = Rect::from_min_size(pos2(0.0, 0.0), egui::vec2(200.0, 120.0));
    let shape = Shape::image(
        rig.layer.texture_id(),
        screen,
        Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
        Color32::WHITE,
    );
    let ctx = egui::Context::default();
    let mut warmup = ctx.run_ui(egui::RawInput::default(), |_| {});
    warmup.textures_delta.clear();
    let jobs = ctx.tessellate(vec![ClippedShape::new(screen, shape)], 1.0);
    let descriptor = egui_wgpu::ScreenDescriptor {
        size_in_pixels: [200, 120],
        pixels_per_point: 1.0,
    };
    let target = rig.gpu.target("test swap chain", 200, 120);
    let view = target.create_view(&wgpu::TextureViewDescriptor::default());
    let mut encoder = rig
        .gpu
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    let extra = rig.renderer.update_buffers(
        &rig.gpu.device,
        &rig.gpu.queue,
        &mut encoder,
        &jobs,
        &descriptor,
    );
    {
        let mut pass = encoder
            .begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("egui"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            })
            .forget_lifetime();
        rig.renderer.render(&mut pass, &jobs, &descriptor);
    }
    rig.gpu
        .queue
        .submit(extra.into_iter().chain([encoder.finish()]));
    let got = rig.gpu.read_rgba8(&target);
    let worst = got
        .iter()
        .zip(&want)
        .map(|(a, b)| a.abs_diff(*b))
        .max()
        .unwrap();
    assert!(worst <= 1, "egui changed the layer by up to {worst} levels");
}

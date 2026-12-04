//! The bubble's per-size scene: backdrop texture, glass / reference renderers, layers demo.

use dbb_glass::{
    glass::GlassRenderer,
    reference::{ReferenceLayer, ReferenceRenderer},
};

use super::{Gfx, BACKDROP_FORMAT};
use crate::{
    demo::{DemoFacts, LayersDemo},
    settings::{Card, Settings},
};

/// Colour the bubble's layer is cleared to: the test card, or transparent.
fn clear_colour(settings: &Settings) -> wgpu::Color {
    match settings.card.clear_rgb() {
        Some([r, g, b]) => wgpu::Color {
            r: f64::from(r),
            g: f64::from(g),
            b: f64::from(b),
            a: 1.0,
        },
        None => wgpu::Color::TRANSPARENT,
    }
}

/// Per-size resources: the backdrop texture (the captured window rect), the reworked glass
/// renderer and the reference renderer with its layer adapter, and the layers demo when it is
/// switched on. All are kept in step with the settings; the active one is chosen at draw time.
pub struct Scene {
    pub size: [u32; 2],
    pub backdrop: wgpu::Texture,
    /// Which backdrop (`Running::backdrop_gen`) the texture holds; 0 = none or a test card.
    /// Only the per-frame log reads it.
    pub gen: u64,
    glass: GlassRenderer,
    reference: ReferenceRenderer,
    reference_layer: ReferenceLayer,
    /// The layers demo: built when `layers_demo` is on, dropped when it is off.
    demo: Option<LayersDemo>,
    has_backdrop: bool,
}

impl Scene {
    pub fn new(gfx: &Gfx, size: [u32; 2], settings: &Settings) -> Self {
        let gpu = &gfx.gpu;
        let backdrop = gpu.backdrop_texture("backdrop", size[0], size[1], BACKDROP_FORMAT);
        let centre = [(size[0] / 2) as i32, (size[1] / 2) as i32];
        let glass = Self::build_glass(gfx, &backdrop, centre, settings);
        let (reference, reference_layer) = Self::build_reference(gfx, &backdrop, centre, settings);
        let demo = Self::demo_wanted(settings)
            .then(|| LayersDemo::new(gfx, &backdrop, size, clear_colour(settings), settings));
        Self {
            size,
            backdrop,
            gen: 0,
            glass,
            reference,
            reference_layer,
            demo,
            has_backdrop: false,
        }
    }

    /// The demo scene exists while its checkbox is on (the reference shader cannot run with it).
    fn demo_wanted(settings: &Settings) -> bool {
        settings.layers_demo && !settings.use_reference
    }

    /// The demo draws the frame: it exists, and the self-test's probe (which always takes the
    /// plain path) is not showing.
    pub fn demo_in_use(&self, settings: &Settings) -> bool {
        self.demo.is_some() && settings.card != Card::Probe && !settings.use_reference
    }

    /// What the plan of the demo scene looks like, for the panel; `None` when it is not drawing.
    pub fn demo_facts(&self, settings: &Settings) -> Option<DemoFacts> {
        self.demo
            .as_ref()
            .filter(|_| self.demo_in_use(settings))
            .map(LayersDemo::facts)
    }

    fn centre(&self) -> [i32; 2] {
        [(self.size[0] / 2) as i32, (self.size[1] / 2) as i32]
    }

    fn build_glass(
        gfx: &Gfx,
        backdrop: &wgpu::Texture,
        centre: [i32; 2],
        settings: &Settings,
    ) -> GlassRenderer {
        GlassRenderer::with_pipelines(
            &gfx.gpu,
            &gfx.glass,
            Some(&gfx.blur),
            backdrop,
            centre,
            &settings.effective_glass(),
            None,
        )
    }

    fn build_reference(
        gfx: &Gfx,
        backdrop: &wgpu::Texture,
        centre: [i32; 2],
        settings: &Settings,
    ) -> (ReferenceRenderer, ReferenceLayer) {
        let params = settings.ref_params();
        let renderer = ReferenceRenderer::with_pipeline(
            &gfx.gpu,
            &gfx.reference,
            backdrop,
            centre,
            settings.glass_size(),
            &params,
        );
        let layer = ReferenceLayer::new(
            &gfx.gpu,
            &gfx.reference_layer,
            &renderer,
            backdrop,
            &params,
            settings.glass.debug_rect,
        );
        (renderer, layer)
    }

    /// Brings the renderers in line with the settings: a uniform write when only look
    /// values changed, a rebuild (cached pipelines, new small textures) when the size, the
    /// blur kernel or the margin changed.
    pub fn sync(&mut self, gfx: &Gfx, settings: &Settings) {
        match (&mut self.demo, Self::demo_wanted(settings)) {
            (None, true) => {
                self.demo = Some(LayersDemo::new(
                    gfx,
                    &self.backdrop,
                    self.size,
                    clear_colour(settings),
                    settings,
                ));
            }
            (Some(_), false) => self.demo = None,
            (Some(demo), true) => demo.sync(&gfx.gpu, settings, clear_colour(settings)),
            (None, false) => {}
        }
        if self.demo_in_use(settings) {
            // The plain renderers are idle: the sync that ends the demo (or the probe) brings
            // them up to date before they draw again.
            return;
        }
        let params = settings.effective_glass();
        if self.glass.needs_rebuild(&params) {
            self.glass = Self::build_glass(gfx, &self.backdrop, self.centre(), settings);
        } else {
            self.glass.set_params(&gfx.gpu.queue, &params);
        }
        let size = settings.glass_size();
        if [self.reference.rect.w, self.reference.rect.h] != size {
            let (r, l) = Self::build_reference(gfx, &self.backdrop, self.centre(), settings);
            self.reference = r;
            self.reference_layer = l;
        } else {
            let ref_params = settings.ref_params();
            self.reference.set_params(&gfx.gpu.queue, &ref_params);
            self.reference_layer
                .set_params(&gfx.gpu.queue, &ref_params, settings.glass.debug_rect);
        }
    }

    /// `bgra` must be exactly the backdrop size.
    pub fn upload(&mut self, gfx: &Gfx, bgra: &[u8]) {
        let [w, h] = self.size;
        debug_assert_eq!(bgra.len(), (w * h * 4) as usize);
        gfx.gpu.queue.write_texture(
            self.backdrop.as_image_copy(),
            bgra,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(w * 4),
                rows_per_image: Some(h),
            },
            wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
        );
        self.has_backdrop = true;
        if let Some(demo) = &mut self.demo {
            demo.backdrop_changed();
        }
    }

    /// Brings the demo scene's GPU state up to date before a frame is recorded; a no-op when
    /// the demo is not drawing. `Ok(true)` when a frame must be drawn, `Ok(false)` when nothing
    /// changed since the last call (and the scene did no work).
    pub fn prepare(&mut self, gfx: &Gfx, settings: &Settings) -> Result<bool, String> {
        if !self.demo_in_use(settings) {
            return Ok(true);
        }
        match &mut self.demo {
            Some(demo) => demo
                .prepare(&gfx.gpu)
                .map_err(|e| format!("layers demo: {e}")),
            None => Ok(true),
        }
    }

    pub fn has_backdrop(&self) -> bool {
        self.has_backdrop
    }

    /// False while the window size and the glass size disagree (a resize is in flight):
    /// the draw rect would leave the target, which wgpu rejects.
    pub fn fits(&self, settings: &Settings) -> bool {
        let rect = settings
            .effective_glass()
            .draw_rect([self.centre()[0], self.centre()[1]]);
        rect.x >= 0
            && rect.y >= 0
            && rect.x as u32 + rect.w <= self.size[0]
            && rect.y as u32 + rect.h <= self.size[1]
            && settings.glass_size()[0] <= self.size[0]
            && settings.glass_size()[1] <= self.size[1]
    }

    /// Names of the timed passes of the active look, in slot order. Valid after `prepare`
    /// (the demo's plan decides its passes). Borrowed: nothing is allocated per frame.
    pub fn pass_names(&self, settings: &Settings) -> PassNames<'_> {
        if let Some(demo) = self.demo.as_ref().filter(|_| self.demo_in_use(settings)) {
            return PassNames::Plan(demo.passes());
        }
        PassNames::Fixed(if settings.use_reference {
            &["reference", "layer"]
        } else if self.glass.blur.is_some() {
            &["blur H", "blur V", "glass"]
        } else {
            &["glass"]
        })
    }

    /// Records the whole bubble: clear (transparent, or the test card), then the active look
    /// (the demo scene does its own clear). The target must be `size` pixels and
    /// `Rgba8Unorm`; the demo needs `prepare` first.
    pub fn encode(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        settings: &Settings,
        ts: Option<(&wgpu::QuerySet, u32)>,
    ) {
        if let Some(demo) = self.demo.as_ref().filter(|_| self.demo_in_use(settings)) {
            demo.encode(encoder, target, ts);
            return;
        }
        let clear = clear_colour(settings);
        drop(encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("clear"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(clear),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        }));
        if settings.use_reference {
            self.reference.encode(encoder, ts);
            self.reference_layer.encode(encoder, target, ts);
        } else {
            self.glass.encode(encoder, target, ts);
        }
    }
}

/// The names of a frame's timed passes, borrowed from where they live (a static table for the
/// plain looks, the demo's plan for the layers demo).
#[derive(Clone, Copy)]
pub enum PassNames<'a> {
    Fixed(&'static [&'static str]),
    Plan(&'a [dbb_glass::layers::PassLabel]),
}

impl PassNames<'_> {
    pub fn len(&self) -> usize {
        match self {
            PassNames::Fixed(n) => n.len(),
            PassNames::Plan(n) => n.len(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn iter(&self) -> impl Iterator<Item = &str> + '_ {
        let (fixed, plan): (&[&'static str], &[dbb_glass::layers::PassLabel]) = match self {
            PassNames::Fixed(n) => (n, &[]),
            PassNames::Plan(n) => (&[], n),
        };
        fixed.iter().copied().chain(plan.iter().map(|n| &**n))
    }
}

//! The live preview strip of the Appearance page (W15b): a sample backdrop, or a crop of the real wallpaper, with a glass
//! pill on it, drawn by `dbb_glass` from the current settings into an offscreen texture that egui shows as an image.
//!
//! Event driven: [`Preview::update`] draws only when the look, the size or the backdrop changed since the last call, so an
//! idle window costs nothing. The glass is our shader (refraction, rim light, dark edge), not DWM's host backdrop, so the
//! strip shows the look the bars have, whatever the window's own glass does.

mod pattern;

use dbb_glass::look::{base_params, fit_params, without_lens, SettingsLook};
use dbb_glass::{
    wgpu, GlassItem, GlassParams, Gpu, ItemId, ItemKind, LayerPipelines, Scene, SceneOutput,
};

/// The glass pill, in points: about the size of a slice of the top bar.
const PILL_W: f32 = 180.0;
const PILL_H: f32 = 30.0;

/// Everything of the look the preview depends on: the `glass.*` settings the bars use, and the resolved scheme.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    /// `glass.appearance`, 0 clear .. 1 frosted.
    pub appearance: f32,
    pub opacity: f32,
    pub edge_dark: f32,
    /// `glass.blur`: times the default blur.
    pub blur: f32,
    /// `glass.refraction`: times the default lens bending.
    pub refraction: f32,
    /// The light veil (the resolved scheme).
    pub light: bool,
    /// `glass.mode = refraction`: the glass bends the backdrop at its edge. Off is option B (DWM's frosted body and the
    /// overlay's edge), shown here as the same glass without the lens.
    pub refracting: bool,
}

impl Look {
    /// The look of the working copy's `glass.*` keys; `dark` is the resolved scheme of the window.
    pub fn of(g: &dbb_config::Glass, dark: bool) -> Self {
        Self {
            appearance: g.appearance,
            opacity: g.opacity,
            edge_dark: g.edge_dark,
            blur: g.blur,
            refraction: g.refraction,
            light: !dark,
            refracting: g.mode == dbb_config::GlassMode::Refraction,
        }
    }
}

/// A wallpaper crop: straight RGBA8, rows from the top.
#[derive(Clone, Debug)]
pub struct Picture {
    pub rgba: Vec<u8>,
    pub size: [u32; 2],
}

/// The glass parameters of the pill: the bars' mapping from the settings (`dbb_glass::look::base_params`, the one
/// `dbb-shell` uses), with the lens off in option B, and the shadow shrunk or dropped when it would not fit in `room` px
/// around the pill (the scene refuses a glass whose draw rect leaves the canvas).
pub fn pill_params(look: &Look, size: [f32; 2], radius: f32, dpi: f32, room: i64) -> GlassParams {
    let base = base_params(
        &SettingsLook {
            appearance: look.appearance,
            scheme: if look.light { 1.0 } else { 0.0 },
            opacity: look.opacity,
            edge_dark: look.edge_dark,
            blur: look.blur,
            refraction: look.refraction,
            high_contrast: false,
        },
        size,
        radius,
        dpi.round().max(1.0) as u32,
    );
    let base = if look.refracting {
        base
    } else {
        without_lens(base)
    };
    let room = room.clamp(0, i64::from(i32::MAX)) as i32;
    fit_params(base.clone(), room).unwrap_or(GlassParams {
        shadow_opacity: 0.0,
        edge_dark: 0.0,
        ..base
    })
}

/// The sample backdrop: dark blue with an orange and a violet blob, straight RGBA8 (opaque), `w` by `h`.
pub fn sample_backdrop(w: u32, h: u32) -> Vec<u8> {
    let (w, h) = (w.max(1), h.max(1));
    let unit = h as f32; // blobs are round: distances in units of the strip's height
    let blobs = [
        (
            [0.40 * w as f32, 0.55 * unit],
            1.15 * unit,
            [255.0, 138.0, 38.0],
        ),
        (
            [0.62 * w as f32, 0.40 * unit],
            1.35 * unit,
            [138.0, 72.0, 236.0],
        ),
        (
            [0.12 * w as f32, 0.30 * unit],
            0.9 * unit,
            [236.0, 78.0, 140.0],
        ),
    ];
    let mut rgba = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        let v = y as f32 / h as f32;
        let base = [12.0 + 8.0 * v, 22.0 + 16.0 * v, 62.0 + 34.0 * v];
        for x in 0..w {
            let mut c = base;
            for (centre, radius, col) in &blobs {
                let d = (x as f32 - centre[0]).hypot(y as f32 - centre[1]) / radius;
                let a = (-2.2 * d * d).exp() * 0.95;
                for i in 0..3 {
                    c[i] = c[i] * (1.0 - a) + col[i] * a;
                }
            }
            rgba.extend(c.map(|v| v.round().clamp(0.0, 255.0) as u8));
            rgba.push(255);
        }
    }
    rgba
}

/// `src` (straight RGBA8, `from` px) resampled to `to` px, bilinear.
pub fn resample(src: &[u8], from: [u32; 2], to: [u32; 2]) -> Vec<u8> {
    let (sw, sh) = (from[0].max(1), from[1].max(1));
    let (dw, dh) = (to[0].max(1), to[1].max(1));
    let at = |x: u32, y: u32, c: usize| {
        f32::from(src[((y.min(sh - 1) * sw + x.min(sw - 1)) * 4) as usize + c])
    };
    let mut out = Vec::with_capacity((dw * dh * 4) as usize);
    for y in 0..dh {
        let fy = ((y as f32 + 0.5) * sh as f32 / dh as f32 - 0.5).max(0.0);
        let (y0, ty) = (fy as u32, fy.fract());
        for x in 0..dw {
            let fx = ((x as f32 + 0.5) * sw as f32 / dw as f32 - 0.5).max(0.0);
            let (x0, tx) = (fx as u32, fx.fract());
            for c in 0..4 {
                let top = at(x0, y0, c) * (1.0 - tx) + at(x0 + 1, y0, c) * tx;
                let bottom = at(x0, y0 + 1, c) * (1.0 - tx) + at(x0 + 1, y0 + 1, c) * tx;
                out.push((top * (1.0 - ty) + bottom * ty).round().clamp(0.0, 255.0) as u8);
            }
        }
    }
    out
}

/// The pill's size in px in a strip of `size` px at `ppp` pixels per point.
fn pill_px(size: [u32; 2], ppp: f32) -> [f32; 2] {
    [
        (PILL_W * ppp).round().min(size[0] as f32 - 8.0).max(8.0),
        (PILL_H * ppp).round(),
    ]
}

/// The backdrop's pixels with the pattern under the pill, for the resolved scheme (`light`).
fn patterned(base: &[u8], size: [u32; 2], ppp: f32, light: bool) -> Vec<u8> {
    let pill = pill_px(size, ppp);
    let (w, h) = (pill[0] as u32, pill[1] as u32);
    let rect = [
        (size[0] / 2).saturating_sub(w / 2),
        (size[1] / 2).saturating_sub(h / 2),
        w,
        h,
    ];
    let mut rgba = base.to_vec();
    pattern::apply(&mut rgba, size, rect, (pill[1] / 2.0).round(), ppp, light);
    rgba
}

/// Replaces the pixels of `tex` (straight RGBA8, tightly packed rows, the texture's own size).
fn write_rgba8(gpu: &Gpu, tex: &wgpu::Texture, rgba: &[u8]) {
    gpu.queue.write_texture(
        tex.as_image_copy(),
        rgba,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(tex.width() * 4),
            rows_per_image: Some(tex.height()),
        },
        wgpu::Extent3d {
            width: tex.width(),
            height: tex.height(),
            depth_or_array_layers: 1,
        },
    );
}

/// What is built for one size of the strip.
struct Built {
    size: [u32; 2],
    /// The wallpaper crop (or the sample) at the strip's size, without the pattern.
    base: Vec<u8>,
    /// The scheme the pattern in `backdrop` was drawn for.
    pattern_light: bool,
    backdrop: wgpu::Texture,
    target: wgpu::Texture,
    display: wgpu::Texture,
    scene: Scene,
    glass: ItemId,
    id: egui::TextureId,
    /// The look drawn into `display` now.
    drawn: Option<Look>,
    /// Which picture `backdrop` holds (`Preview::picture_gen`).
    picture_gen: u32,
}

pub struct Preview {
    pipelines: LayerPipelines,
    built: Option<Built>,
    picture: Option<Picture>,
    picture_gen: u32,
}

impl Preview {
    pub fn new(gpu: &Gpu) -> Self {
        Self {
            pipelines: LayerPipelines::new(&gpu.device, &gpu.queue),
            built: None,
            picture: None,
            picture_gen: 0,
        }
    }

    /// The wallpaper crop arrived: the next `update` uses it instead of the sample backdrop.
    pub fn set_picture(&mut self, picture: Picture) {
        self.picture = Some(picture);
        self.picture_gen += 1;
    }

    /// Frees the egui texture (the renderer is about to go, or the strip is no longer needed).
    pub fn release(&mut self, renderer: &mut egui_wgpu::Renderer) {
        if let Some(b) = self.built.take() {
            renderer.free_texture(&b.id);
        }
    }

    /// The strip as an egui texture for a `logical` size in points at `ppp` pixels per point, drawn from `look`. Draws
    /// only when something changed since the last call. `None` when the size is unusable or the scene refuses.
    pub fn update(
        &mut self,
        gpu: &Gpu,
        renderer: &mut egui_wgpu::Renderer,
        logical: [f32; 2],
        ppp: f32,
        look: Look,
    ) -> Option<egui::TextureId> {
        let size = [
            (logical[0] * ppp).round().max(16.0) as u32,
            (logical[1] * ppp).round().max(16.0) as u32,
        ];
        if self
            .built
            .as_ref()
            .is_some_and(|b| b.size != size || b.picture_gen != self.picture_gen)
        {
            self.release(renderer);
        }
        if self.built.is_none() {
            self.built = Some(self.build(gpu, renderer, size, ppp, look));
        }
        let b = self.built.as_mut()?;
        if b.pattern_light != look.light {
            // The scheme changed: the pattern's ink changes with it (once, not per frame).
            let rgba = patterned(&b.base, size, ppp, look.light);
            write_rgba8(gpu, &b.backdrop, &rgba);
            b.pattern_light = look.light;
        }
        if b.drawn != Some(look) {
            let dpi = 96.0 * ppp;
            let pill = pill_px(size, ppp);
            let centre = [(size[0] / 2) as i32, (size[1] / 2) as i32];
            let room = ((size[1] as f32 - pill[1]) / 2.0)
                .floor()
                .min(((size[0] as f32 - pill[0]) / 2.0).floor()) as i64;
            let params = pill_params(&look, pill, (pill[1] / 2.0).round(), dpi, room);
            b.scene.set_glass(b.glass, &GlassItem { centre, params });
            match b.scene.prepare(gpu) {
                Ok(_) => {}
                Err(e) => {
                    log::warn!("preview: {e}");
                    return None;
                }
            }
            let mut encoder = gpu.device.create_command_encoder(&Default::default());
            // Composite mode draws onto the target: start from the clean backdrop each time.
            dbb_glass::gpu::copy_full(&mut encoder, &b.backdrop, &b.target);
            b.scene.encode_composite(&mut encoder, None);
            encoder.copy_texture_to_texture(
                b.target.as_image_copy(),
                b.display.as_image_copy(),
                wgpu::Extent3d {
                    width: size[0],
                    height: size[1],
                    depth_or_array_layers: 1,
                },
            );
            gpu.queue.submit([encoder.finish()]);
            b.drawn = Some(look);
        }
        Some(b.id)
    }

    fn build(
        &self,
        gpu: &Gpu,
        renderer: &mut egui_wgpu::Renderer,
        size: [u32; 2],
        ppp: f32,
        look: Look,
    ) -> Built {
        let base = match &self.picture {
            Some(p) => resample(&p.rgba, p.size, size),
            None => sample_backdrop(size[0], size[1]),
        };
        let rgba = patterned(&base, size, ppp, look.light);
        let backdrop = gpu.upload_rgba8("preview-backdrop", &rgba, size[0], size[1]);
        let target = gpu.target("preview-target", size[0], size[1]);
        // egui reads its textures as sRGB; the copy of `target` into this one keeps the bytes and changes the reading.
        let display = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("preview-display"),
            size: wgpu::Extent3d {
                width: size[0],
                height: size[1],
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let view = display.create_view(&wgpu::TextureViewDescriptor::default());
        let id = renderer.register_native_texture(&gpu.device, &view, wgpu::FilterMode::Linear);
        let mut scene = Scene::new(
            gpu,
            &self.pipelines,
            &backdrop,
            SceneOutput::Composite {
                target: target.clone(),
            },
        );
        let params = pill_params(
            &look,
            [PILL_W * ppp, PILL_H * ppp],
            PILL_H * ppp / 2.0,
            96.0 * ppp,
            0,
        );
        let glass = scene.insert(
            0,
            ItemKind::Glass(GlassItem {
                centre: [(size[0] / 2) as i32, (size[1] / 2) as i32],
                params,
            }),
        );
        Built {
            size,
            base,
            pattern_light: look.light,
            backdrop,
            target,
            display,
            scene,
            glass,
            id,
            drawn: None,
            picture_gen: self.picture_gen,
        }
    }
}

#[cfg(test)]
mod tests;

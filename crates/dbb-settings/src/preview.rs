//! The live preview strip of the Appearance page (W15b): a sample backdrop, or a crop of the real wallpaper, with a glass
//! pill on it, drawn by `dbb_glass` from the current settings into an offscreen texture that egui shows as an image.
//!
//! Event driven: [`Preview::update`] draws only when the look, the size or the backdrop changed since the last call, so an
//! idle window costs nothing. The glass is our shader (refraction, rim light, dark edge), not DWM's host backdrop, so the
//! strip shows the look the bars have, whatever the window's own glass does.

use dbb_glass::{
    wgpu, GlassItem, GlassParams, Gpu, ItemId, ItemKind, LayerPipelines, Scene, SceneOutput,
};

/// The glass pill, in points: about the size of a slice of the top bar.
const PILL_W: f32 = 180.0;
const PILL_H: f32 = 30.0;

/// Everything of the look the preview depends on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    /// `glass.appearance`, 0 clear .. 1 frosted.
    pub appearance: f32,
    pub opacity: f32,
    pub edge_dark: f32,
    /// The light veil (the resolved scheme).
    pub light: bool,
}

/// A wallpaper crop: straight RGBA8, rows from the top.
#[derive(Clone, Debug)]
pub struct Picture {
    pub rgba: Vec<u8>,
    pub size: [u32; 2],
}

/// The shader's shadow strength per scheme, and the hairline floor, as the bars use them (`dbb-shell`'s `look.rs`).
const SHADOW_DARK: f32 = 0.05;
const SHADOW_LIGHT: f32 = 0.05 * 0.65;
const HAIRLINE_FLOOR_PX: f32 = 0.7;

/// The glass parameters of the pill: the bars' mapping from the settings (`dbb-shell`'s `base_params`), with the shadow
/// shrunk or dropped when it would not fit in `room` px around the pill (the scene refuses a glass whose draw rect leaves
/// the canvas).
pub fn pill_params(look: &Look, size: [f32; 2], radius: f32, dpi: f32, room: i64) -> GlassParams {
    let d = GlassParams::default();
    let hair = (dpi.max(1.0) / 96.0) / 2.0;
    let scheme = if look.light { 1.0 } else { 0.0 };
    let mut p = GlassParams {
        size_px: size,
        corner_radius_px: radius,
        margin_px: 0,
        opacity: look.opacity,
        appearance: look.appearance,
        scheme,
        edge_dark: look.edge_dark,
        rim_width_px: (d.rim_width_px * hair).max(HAIRLINE_FLOOR_PX),
        dark_width_px: (d.dark_width_px * hair).max(HAIRLINE_FLOOR_PX),
        dark_offset_px: d.dark_offset_px * hair,
        shadow_opacity: SHADOW_DARK + (SHADOW_LIGHT - SHADOW_DARK) * scheme,
        ..d
    };
    if i64::from(p.resolve().margin) > room {
        let min_side = size[0].min(size[1]);
        let reach = (p.shadow_radius_rel.max(0.0) + p.shadow_offset_rel.abs()) * min_side;
        if reach > 0.0 && room >= 1 {
            let k = (room as f32 - 0.5) / reach;
            p.shadow_radius_rel *= k;
            p.shadow_offset_rel *= k;
        }
        if i64::from(p.resolve().margin) > room {
            p.shadow_opacity = 0.0;
        }
    }
    p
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

/// What is built for one size of the strip.
struct Built {
    size: [u32; 2],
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
        if b.drawn != Some(look) {
            let dpi = 96.0 * ppp;
            let pill = [
                (PILL_W * ppp).round().min(size[0] as f32 - 8.0).max(8.0),
                (PILL_H * ppp).round(),
            ];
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
        let rgba = match &self.picture {
            Some(p) => resample(&p.rgba, p.size, size),
            None => sample_backdrop(size[0], size[1]),
        };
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
mod tests {
    use super::*;

    fn look() -> Look {
        Look {
            appearance: 0.5,
            opacity: 1.0,
            edge_dark: 0.5,
            light: false,
        }
    }

    #[test]
    fn the_sample_backdrop_is_opaque_coloured_and_dark_blue_at_the_corner() {
        let (w, h) = (200, 40);
        let px = sample_backdrop(w, h);
        assert_eq!(px.len(), (w * h * 4) as usize);
        assert!(px.chunks(4).all(|p| p[3] == 255));
        let at = |x: u32, y: u32| &px[((y * w + x) * 4) as usize..][..3];
        let corner = at(w - 1, 0);
        assert!(corner[2] > corner[0] && corner[2] > corner[1], "{corner:?}");
        // The orange blob: red clearly above blue.
        let orange = at((0.40 * w as f32) as u32, (0.55 * h as f32) as u32);
        assert!(orange[0] > 150 && orange[0] > orange[2] + 60, "{orange:?}");
    }

    /// The real thing on the GPU (skipped without one): the target keeps the backdrop round the pill, the pill changes
    /// pixels in the middle, and a different look draws again while the same look draws nothing.
    #[test]
    fn the_strip_is_the_backdrop_with_a_pill_on_it() {
        let Ok(gpu) = Gpu::new(wgpu::Backends::DX12) else {
            return;
        };
        let mut renderer = egui_wgpu::Renderer::new(
            &gpu.device,
            dbb_glass::FORMAT,
            egui_wgpu::RendererOptions::default(),
        );
        let mut preview = Preview::new(&gpu);
        let size = [606.0, 70.0];
        let id = preview
            .update(&gpu, &mut renderer, size, 1.0, look())
            .expect("drawn");
        let b = preview.built.as_ref().unwrap();
        assert_eq!((b.size, b.id), ([606, 70], id));
        let backdrop = gpu.read_rgba8(&b.backdrop);
        let target = gpu.read_rgba8(&b.target);
        let at = |px: &[u8], x: usize, y: usize| px[(y * 606 + x) * 4..][..4].to_vec();
        // Far from the pill: the target is the backdrop, and the backdrop is not black.
        assert_eq!(at(&target, 20, 35), at(&backdrop, 20, 35));
        assert!(
            at(&backdrop, 20, 35)[..3].iter().any(|&v| v > 10),
            "{:?}",
            at(&backdrop, 20, 35)
        );
        // Inside the pill the glass changed something.
        assert!((0..30)
            .any(|i| at(&target, 303 - 60 + i * 4, 35) != at(&backdrop, 303 - 60 + i * 4, 35)));
        // The same look draws nothing; another look draws again.
        let drawn = |p: &Preview| p.built.as_ref().unwrap().drawn;
        preview
            .update(&gpu, &mut renderer, size, 1.0, look())
            .unwrap();
        assert_eq!(drawn(&preview), Some(look()));
        let other = Look {
            appearance: 1.0,
            ..look()
        };
        preview
            .update(&gpu, &mut renderer, size, 1.0, other)
            .unwrap();
        assert_eq!(drawn(&preview), Some(other));
        assert_eq!(gpu.error_count(), 0);
    }

    #[test]
    fn resampling_keeps_a_flat_picture_and_the_size() {
        let src: Vec<u8> = (0..4 * 3 * 4)
            .map(|i| if i % 4 == 3 { 255 } else { 100 })
            .collect();
        let out = resample(&src, [4, 3], [10, 7]);
        assert_eq!(out.len(), 10 * 7 * 4);
        assert!(out.chunks(4).all(|p| p == [100, 100, 100, 255]));
    }

    #[test]
    fn the_pill_takes_the_settings_and_its_shadow_fits_the_room() {
        let l = Look {
            appearance: 0.25,
            opacity: 0.8,
            edge_dark: 0.3,
            light: true,
        };
        let p = pill_params(&l, [180.0, 30.0], 15.0, 96.0, 20);
        assert_eq!(
            (p.appearance, p.opacity, p.edge_dark, p.scheme),
            (0.25, 0.8, 0.3, 1.0)
        );
        assert_eq!((p.size_px, p.corner_radius_px), ([180.0, 30.0], 15.0));
        assert!(i64::from(p.resolve().margin) <= 20);
        // No room at all: the shadow goes.
        let none = pill_params(&look(), [180.0, 30.0], 15.0, 96.0, 0);
        assert_eq!(none.shadow_opacity, 0.0);
        assert_eq!(
            pill_params(&look(), [180.0, 30.0], 15.0, 96.0, 100).scheme,
            0.0
        );
    }
}

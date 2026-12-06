// Derived from https://github.com/arya3d/liquid-glass-webgpu (src/GlassRenderer.ts),
// Copyright (c) 2026 arya3d, MIT License. See THIRD_PARTY_NOTICES.md at the repo root.

//! The glass pass for one glass, without a scene: [`GlassRenderer`] owns the blur chain, the
//! uniform buffer and the draw, and [`GlassPipeline`] is the part built once per device.
//!
//! This is the fast path for a program that draws exactly one glass. For several glasses, or
//! content above and below them, use [`Scene`](crate::Scene), which plans and encodes the
//! same passes per item.
//!
//! Two output modes, same shader (`glass.wgsl`), same premultiplied output:
//! * `Composite`: blended (src-over, premultiplied) onto a full-size image that already
//!   holds the backdrop; viewport and scissor are the draw rect.
//! * `Layer`: written as-is into a transparent rect-sized texture, the content of a
//!   DirectComposition premultiplied-alpha swap chain.
//!
//! The draw is one fullscreen triangle clipped to the draw rect ([`GlassParams::draw_rect`]:
//! the glass plus its resolved margin, which holds the shadow and the dark-line film).
//! Appearance, blur scale, size and the margin-driving settings change the blur kernel or the
//! rect, so they need a new renderer ([`GlassRenderer::needs_rebuild`]); every other parameter
//! is one uniform write ([`GlassRenderer::set_params`]).

use wgpu::util::DeviceExt;

use crate::{
    blur::{BlurChain, BlurPipeline},
    geom::Rect,
    gpu::{
        clamp_linear_sampler, fullscreen_pipeline, pass_bind_group_layout, timestamp_writes, Gpu,
    },
    params::{GlassParams, GLASS_UNIFORM_BYTES},
};

/// Glass pass slot inside one frame's timestamp range (after the two blur passes).
pub const SLOT_GLASS: u32 = 2;

/// Where the glass pass writes. Both modes produce the same premultiplied pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OutputMode {
    /// Src-over onto a full-size image that already holds the backdrop (the target is loaded,
    /// not cleared). The canvas is the target.
    Composite,
    /// Written as-is into a transparent texture the size of the draw rect, which is what a
    /// premultiplied-alpha swap chain presents. Outside the glass the pixels are the shadow
    /// and dark-line film, `(0, 0, 0, a)`.
    Layer,
}

/// Shader module, layout, sampler and pipeline of the glass pass for one output mode.
/// Built once per device; a live tool that rebuilds renderers while a slider moves reuses it.
#[derive(Clone)]
pub struct GlassPipeline {
    pub(crate) layout: wgpu::BindGroupLayout,
    pub(crate) pipeline: wgpu::RenderPipeline,
    pub(crate) sampler: wgpu::Sampler,
    mode: OutputMode,
}

impl GlassPipeline {
    /// Compiles `glass.wgsl` and builds the pipeline for `mode`. Do this once per device and
    /// output mode.
    pub fn new(device: &wgpu::Device, mode: OutputMode) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("glass"),
            source: wgpu::ShaderSource::Wgsl(include_str!("../shaders/glass.wgsl").into()),
        });
        let layout = pass_bind_group_layout(device, "glass layout");
        let blend = match mode {
            OutputMode::Composite => Some(wgpu::BlendState {
                color: wgpu::BlendComponent {
                    src_factor: wgpu::BlendFactor::One,
                    dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                    operation: wgpu::BlendOperation::Add,
                },
                alpha: wgpu::BlendComponent {
                    src_factor: wgpu::BlendFactor::One,
                    dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                    operation: wgpu::BlendOperation::Add,
                },
            }),
            OutputMode::Layer => None,
        };
        let pipeline = fullscreen_pipeline(device, "glass", &module, &layout, blend);
        Self {
            layout,
            pipeline,
            sampler: clamp_linear_sampler(device),
            mode,
        }
    }
}

/// One glass: its blur chain, uniform buffer and bind group, built for one backdrop, position
/// and parameter set.
pub struct GlassRenderer {
    pipeline: wgpu::RenderPipeline,
    bind_group: wgpu::BindGroup,
    uniforms: wgpu::Buffer,
    /// The blur chain, `None` when the resolved blur is off (`blur_scale` 0), in which case the
    /// glass samples the sharp backdrop.
    pub blur: Option<BlurChain>,
    /// The draw rect on the canvas: the glass plus its margin.
    pub rect: Rect,
    mode: OutputMode,
    params: GlassParams,
    backdrop_size: [u32; 2],
    blur_region: Rect,
}

impl GlassRenderer {
    /// Builds the pipelines and the renderer for a glass centred at `centre` (canvas pixels) over
    /// `backdrop`. `blur_region`: region of the backdrop to blur. `None` blurs the draw rect
    /// only.
    pub fn new(
        gpu: &Gpu,
        backdrop: &wgpu::Texture,
        centre: [i32; 2],
        params: &GlassParams,
        mode: OutputMode,
        blur_region: Option<Rect>,
    ) -> Self {
        let glass = GlassPipeline::new(&gpu.device, mode);
        let blur = params
            .resolve()
            .blurs()
            .then(|| BlurPipeline::new(&gpu.device));
        Self::with_pipelines(
            gpu,
            &glass,
            blur.as_ref(),
            backdrop,
            centre,
            params,
            blur_region,
        )
    }

    /// Same as `new`, reusing already built pipelines. `blur` is only used when
    /// the resolved blur sigma is above 0.
    pub fn with_pipelines(
        gpu: &Gpu,
        glass: &GlassPipeline,
        blur: Option<&BlurPipeline>,
        backdrop: &wgpu::Texture,
        centre: [i32; 2],
        params: &GlassParams,
        blur_region: Option<Rect>,
    ) -> Self {
        let device = &gpu.device;
        let rect = params.draw_rect(centre);
        let backdrop_size = [backdrop.width(), backdrop.height()];

        let resolved = params.resolve();
        let blur = match (resolved.blurs(), blur) {
            (true, Some(shared)) => Some(BlurChain::with_pipeline(
                gpu,
                shared,
                backdrop,
                blur_region.unwrap_or(rect),
                resolved.chain_sigma_px(),
                resolved.chain_decimation(),
            )),
            _ => None,
        };
        // Whatever texture the glass samples, `blur_region` tells the shader what it covers.
        let blur_region = blur.as_ref().map_or(
            Rect {
                x: 0,
                y: 0,
                w: backdrop_size[0],
                h: backdrop_size[1],
            },
            |b| b.region,
        );

        let uniforms = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("glass uniforms"),
            contents: &[0u8; GLASS_UNIFORM_BYTES as usize],
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });

        let source_view = match &blur {
            Some(chain) => chain
                .output()
                .create_view(&wgpu::TextureViewDescriptor::default()),
            None => backdrop.create_view(&wgpu::TextureViewDescriptor::default()),
        };
        let bind_group = glass_bind_group(device, glass, &uniforms, &source_view);

        let renderer = Self {
            pipeline: glass.pipeline.clone(),
            bind_group,
            uniforms,
            blur,
            rect,
            mode: glass.mode,
            params: params.clone(),
            backdrop_size,
            blur_region,
        };
        renderer.update_uniforms(&gpu.queue);
        renderer
    }

    /// True when `new_params` changes something baked into textures, the blur kernel or
    /// the draw rect, so the renderer has to be rebuilt instead of `set_params`. Compared on
    /// the resolved values: Appearance and blur scale rebuild through the sigma, the shadow
    /// and spill settings through the margin; everything else is a uniform write.
    pub fn needs_rebuild(&self, new_params: &GlassParams) -> bool {
        let (old, new) = (self.params.resolve(), new_params.resolve());
        self.params.size_px != new_params.size_px
            || old.margin != new.margin
            || old.sigma_px != new.sigma_px
            || old.decimation != new.decimation
            || old.blurs() != new.blurs()
    }

    /// Live update of every parameter that only lives in the uniform buffer. Call
    /// `needs_rebuild` first; one small buffer write, no allocation on our side.
    pub fn set_params(&mut self, queue: &wgpu::Queue, params: &GlassParams) {
        self.params = params.clone();
        self.update_uniforms(queue);
    }

    /// One small buffer write, no allocation on our side.
    pub fn update_uniforms(&self, queue: &wgpu::Queue) {
        let origin = match self.mode {
            OutputMode::Composite => [self.rect.x as f32, self.rect.y as f32],
            OutputMode::Layer => [0.0, 0.0],
        };
        let data = self
            .params
            .pack(self.rect, origin, self.backdrop_size, self.blur_region);
        queue.write_buffer(&self.uniforms, 0, bytemuck::cast_slice(&data));
    }

    /// Records blur passes (if any) and the single glass draw. `target` is the full-size
    /// image (Composite, loaded as-is) or the rect-sized layer texture (Layer, cleared).
    pub fn encode(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        ts: Option<(&wgpu::QuerySet, u32)>,
    ) {
        if let Some(blur) = &self.blur {
            blur.encode(encoder, ts);
        }
        let load = match self.mode {
            OutputMode::Composite => wgpu::LoadOp::Load,
            OutputMode::Layer => wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
        };
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("glass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: timestamp_writes(
                ts,
                if self.blur.is_some() { SLOT_GLASS } else { 0 },
            ),
            occlusion_query_set: None,
            multiview_mask: None,
        });
        if self.mode == OutputMode::Composite {
            let r = self.rect;
            pass.set_viewport(r.x as f32, r.y as f32, r.w as f32, r.h as f32, 0.0, 1.0);
            pass.set_scissor_rect(r.x as u32, r.y as u32, r.w, r.h);
        }
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.bind_group, &[]);
        pass.draw(0..3, 0..1);
    }
}

/// The bind group of one glass: its uniform buffer, the sampler and the texture it reads.
fn glass_bind_group(
    device: &wgpu::Device,
    glass: &GlassPipeline,
    uniforms: &wgpu::Buffer,
    source_view: &wgpu::TextureView,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("glass"),
        layout: &glass.layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: uniforms.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::Sampler(&glass.sampler),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::TextureView(source_view),
            },
        ],
    })
}

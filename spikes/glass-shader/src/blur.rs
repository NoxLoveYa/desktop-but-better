//! Separable Gaussian pre-blur with the linear-sampling trick.
//!
//! Only the draw rect of the glass is blurred (not the whole backdrop). The horizontal
//! pass writes the rect plus `pad` rows above and below, so the vertical pass has its
//! taps. Optional half resolution: both passes then render at half size (the horizontal
//! pass reads the full-resolution backdrop, so it decimates for free).

use wgpu::util::DeviceExt;

use crate::gpu::{
    clamp_linear_sampler, fullscreen_pipeline, pass_bind_group_layout, timestamp_writes, Gpu, Rect,
};

/// Taps per side after pairing (radius 32 px, sigma up to ~10.6).
pub const MAX_TAPS: usize = 16;
pub const MAX_SIGMA: f32 = 10.0;

/// Pass slots inside one frame's timestamp range.
pub const SLOT_HORIZONTAL: u32 = 0;
pub const SLOT_VERTICAL: u32 = 1;

pub struct Kernel {
    pub centre: f32,
    /// (offset in px, combined weight) per side.
    pub taps: Vec<[f32; 2]>,
}

impl Kernel {
    /// Discrete Gaussian of radius `2 * taps` (3 sigma rounded up to an even radius),
    /// neighbouring weights merged into one bilinear fetch each.
    pub fn gaussian(sigma: f32) -> Self {
        let sigma = sigma.clamp(0.1, MAX_SIGMA);
        let pairs = (((3.0 * sigma).ceil() as usize).div_ceil(2)).clamp(1, MAX_TAPS);
        let weights = discrete_weights(sigma, pairs * 2);
        let mut taps = Vec::with_capacity(pairs);
        for k in 0..pairs {
            let (i, j) = (2 * k + 1, 2 * k + 2);
            let (wi, wj) = (weights[i], weights[j]);
            let weight = wi + wj;
            taps.push([(i as f32 * wi + j as f32 * wj) / weight, weight]);
        }
        Self {
            centre: weights[0],
            taps,
        }
    }

    pub fn radius(&self) -> u32 {
        2 * self.taps.len() as u32
    }
}

/// Normalised one-sided weights w[0..=radius] (w[0] is the centre, the rest count twice).
pub fn discrete_weights(sigma: f32, radius: usize) -> Vec<f32> {
    let raw: Vec<f32> = (0..=radius)
        .map(|i| (-((i * i) as f32) / (2.0 * sigma * sigma)).exp())
        .collect();
    let total = raw[0] + 2.0 * raw[1..].iter().sum::<f32>();
    raw.iter().map(|w| w / total).collect()
}

struct BlurPass {
    bind_group: wgpu::BindGroup,
    target: wgpu::Texture,
    target_view: wgpu::TextureView,
    // Kept so the uniform lives as long as the bind group; written once.
    _uniforms: wgpu::Buffer,
}

/// Shader module, layout, sampler and pipeline of the blur. Built once per device and
/// shared by every chain, so a live tool that rebuilds chains while a slider moves does
/// not recompile the shader.
#[derive(Clone)]
pub struct BlurPipeline {
    layout: wgpu::BindGroupLayout,
    pipeline: wgpu::RenderPipeline,
    sampler: wgpu::Sampler,
}

impl BlurPipeline {
    pub fn new(device: &wgpu::Device) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("blur"),
            source: wgpu::ShaderSource::Wgsl(include_str!("../shaders/blur.wgsl").into()),
        });
        let layout = pass_bind_group_layout(device, "blur layout");
        let pipeline = fullscreen_pipeline(device, "blur", &module, &layout, None);
        Self {
            layout,
            pipeline,
            sampler: clamp_linear_sampler(device),
        }
    }
}

pub struct BlurChain {
    pipeline: wgpu::RenderPipeline,
    horizontal: BlurPass,
    vertical: BlurPass,
    /// Backdrop region the output covers (size rounded up to a multiple of the scale).
    pub region: Rect,
}

#[allow(clippy::too_many_arguments)]
fn pack_uniforms(
    kernel: &Kernel,
    src_origin: [f32; 2],
    src_extent: [f32; 2],
    axis_uv_per_px: [f32; 2],
    out_size: [f32; 2],
) -> [u32; 80] {
    let mut data = [0u32; 80];
    let head = [
        src_origin[0],
        src_origin[1],
        src_extent[0],
        src_extent[1],
        axis_uv_per_px[0],
        axis_uv_per_px[1],
        out_size[0],
        out_size[1],
    ];
    for (slot, value) in data.iter_mut().zip(head) {
        *slot = value.to_bits();
    }
    data[8] = kernel.taps.len() as u32;
    // taps[0] at u32 index 12, then one vec4 per tap.
    data[12] = 0.0f32.to_bits();
    data[13] = kernel.centre.to_bits();
    for (k, tap) in kernel.taps.iter().enumerate() {
        data[16 + 4 * k] = tap[0].to_bits();
        data[17 + 4 * k] = tap[1].to_bits();
    }
    data
}

impl BlurChain {
    pub fn new(
        gpu: &Gpu,
        backdrop: &wgpu::Texture,
        region: Rect,
        sigma: f32,
        half_res: bool,
    ) -> Self {
        let shared = BlurPipeline::new(&gpu.device);
        Self::with_pipeline(gpu, &shared, backdrop, region, sigma, half_res)
    }

    pub fn with_pipeline(
        gpu: &Gpu,
        shared: &BlurPipeline,
        backdrop: &wgpu::Texture,
        region: Rect,
        sigma: f32,
        half_res: bool,
    ) -> Self {
        let device = &gpu.device;
        let (layout, pipeline, sampler) = (&shared.layout, &shared.pipeline, &shared.sampler);
        let scale: u32 = if half_res { 2 } else { 1 };
        let kernel = Kernel::gaussian(sigma);
        let pad = kernel.radius().next_multiple_of(scale);
        let region = Rect {
            w: region.w.next_multiple_of(scale),
            h: region.h.next_multiple_of(scale),
            ..region
        };
        let (bw, bh) = (backdrop.width() as f32, backdrop.height() as f32);
        let (rw, rh, padf) = (region.w as f32, region.h as f32, pad as f32);

        let make_pass =
            |label: &str, source: &wgpu::Texture, target_size: [u32; 2], uniforms: [u32; 80]| {
                let buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some(label),
                    contents: bytemuck::cast_slice(&uniforms),
                    usage: wgpu::BufferUsages::UNIFORM,
                });
                let target = gpu.target(label, target_size[0], target_size[1]);
                let source_view = source.create_view(&wgpu::TextureViewDescriptor::default());
                let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some(label),
                    layout,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: buffer.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::Sampler(sampler),
                        },
                        wgpu::BindGroupEntry {
                            binding: 2,
                            resource: wgpu::BindingResource::TextureView(&source_view),
                        },
                    ],
                });
                BlurPass {
                    bind_group,
                    target_view: target.create_view(&wgpu::TextureViewDescriptor::default()),
                    target,
                    _uniforms: buffer,
                }
            };

        let h_size = [region.w / scale, (region.h + 2 * pad) / scale];
        let v_size = [region.w / scale, region.h / scale];

        // Horizontal: backdrop -> (region + pad rows above and below).
        let h_uniforms = pack_uniforms(
            &kernel,
            [region.x as f32 / bw, (region.y as f32 - padf) / bh],
            [rw / bw, (rh + 2.0 * padf) / bh],
            [1.0 / bw, 0.0],
            [h_size[0] as f32, h_size[1] as f32],
        );
        let horizontal = make_pass("blur horizontal", backdrop, h_size, h_uniforms);

        // Vertical: horizontal target -> region.
        let v_uniforms = pack_uniforms(
            &kernel,
            [0.0, padf / (rh + 2.0 * padf)],
            [1.0, rh / (rh + 2.0 * padf)],
            [0.0, 1.0 / (rh + 2.0 * padf)],
            [v_size[0] as f32, v_size[1] as f32],
        );
        let vertical = make_pass("blur vertical", &horizontal.target, v_size, v_uniforms);

        Self {
            pipeline: pipeline.clone(),
            horizontal,
            vertical,
            region,
        }
    }

    pub fn output(&self) -> &wgpu::Texture {
        &self.vertical.target
    }

    pub fn encode(&self, encoder: &mut wgpu::CommandEncoder, ts: Option<(&wgpu::QuerySet, u32)>) {
        for (pass, slot) in [
            (&self.horizontal, SLOT_HORIZONTAL),
            (&self.vertical, SLOT_VERTICAL),
        ] {
            let mut rpass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("blur"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &pass.target_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: timestamp_writes(ts, slot),
                occlusion_query_set: None,
                multiview_mask: None,
            });
            rpass.set_pipeline(&self.pipeline);
            rpass.set_bind_group(0, &pass.bind_group, &[]);
            rpass.draw(0..3, 0..1);
        }
    }
}

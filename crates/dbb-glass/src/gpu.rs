//! The wgpu device wrapper and the pass building blocks the other modules share.
//!
//! [`Gpu`] bundles a device and queue and counts every uncaptured wgpu error, so a tool can
//! fail on a validation error instead of ignoring it. [`Gpu::new`] makes a headless device (no
//! window, no surface); a windowed program wraps its own device with [`Gpu::from_parts`].
//!
//! Every intermediate and output texture of the library is [`FORMAT`]: 8-bit unorm, no sRGB
//! view, so blur and blending run on gamma-space values. The free functions at the end
//! ([`timestamp_writes`], [`pass_bind_group_layout`], [`clamp_linear_sampler`],
//! [`fullscreen_pipeline`], [`copy_full`]) are the pieces of a pass; use them to add a custom
//! pass next to the library's.

use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc, Mutex, PoisonError,
};

/// Distinct uncaptured-error messages the handler logs; more are only counted.
const MAX_DISTINCT_ERRORS: usize = 32;

/// Format of every texture the library creates and expects as a render target: `Rgba8Unorm`.
/// Colour values are gamma-space, and alpha is premultiplied wherever a layer is written.
pub const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

/// Why `Gpu::new` found no usable device.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum GpuError {
    /// No adapter on the requested backends; the string is wgpu's message.
    NoAdapter(String),
    /// The adapter refused the device; the string is wgpu's message.
    NoDevice(String),
}

impl std::fmt::Display for GpuError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoAdapter(why) => write!(f, "no adapter: {why}"),
            Self::NoDevice(why) => write!(f, "no device: {why}"),
        }
    }
}

impl std::error::Error for GpuError {}

/// A wgpu device and queue plus an error counter.
///
/// The fields are public because a consumer builds its own surfaces, encoders and uploads with
/// them; the helpers below cover the common texture work.
pub struct Gpu {
    /// The wgpu device every pipeline and texture of the library is created on.
    pub device: wgpu::Device,
    /// The queue that submits the encoders.
    pub queue: wgpu::Queue,
    /// Adapter name, backend and driver, for logs.
    pub info: wgpu::AdapterInfo,
    /// Whether the device was created with `TIMESTAMP_QUERY`. [`PassTimer`](crate::PassTimer)
    /// measures nothing without it.
    pub timestamps: bool,
    errors: Arc<AtomicUsize>,
}

impl Gpu {
    /// Opens the high-performance adapter of `backends` and a device on it, with
    /// `TIMESTAMP_QUERY` when the adapter has it. No window or surface is involved.
    ///
    /// ```no_run
    /// use dbb_glass::{wgpu, Gpu};
    ///
    /// let gpu = Gpu::new(wgpu::Backends::PRIMARY)?;
    /// println!("{} ({:?})", gpu.info.name, gpu.info.backend);
    /// # Ok::<(), dbb_glass::GpuError>(())
    /// ```
    pub fn new(backends: wgpu::Backends) -> Result<Self, GpuError> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends,
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            ..Default::default()
        }))
        .map_err(|e| GpuError::NoAdapter(e.to_string()))?;

        let timestamps = adapter.features().contains(wgpu::Features::TIMESTAMP_QUERY);
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("glass-shader spike"),
            required_features: if timestamps {
                wgpu::Features::TIMESTAMP_QUERY
            } else {
                wgpu::Features::empty()
            },
            ..Default::default()
        }))
        .map_err(|e| GpuError::NoDevice(e.to_string()))?;

        // A headless tool has a console: its errors also go to stderr.
        Ok(Self::wrap(
            device,
            queue,
            adapter.get_info(),
            timestamps,
            true,
        ))
    }

    /// Wraps a device made elsewhere (a windowed tool needs an adapter that can present to
    /// its surfaces) and counts its uncaptured errors like `new` does. Each distinct error
    /// message is logged once through [`log`] (`error` level); a GUI process has no console,
    /// so nothing goes to stderr.
    ///
    /// This installs the device's uncaptured-error handler, replacing one set earlier (wgpu
    /// cannot chain handlers). A program with its own handler sets it after this call; the
    /// count of [`error_count`](Self::error_count) then stops.
    pub fn from_parts(
        device: wgpu::Device,
        queue: wgpu::Queue,
        info: wgpu::AdapterInfo,
        timestamps: bool,
    ) -> Self {
        Self::wrap(device, queue, info, timestamps, false)
    }

    fn wrap(
        device: wgpu::Device,
        queue: wgpu::Queue,
        info: wgpu::AdapterInfo,
        timestamps: bool,
        to_stderr: bool,
    ) -> Self {
        let errors = Arc::new(AtomicUsize::new(0));
        let counter = errors.clone();
        let seen = Mutex::new(Vec::<String>::new());
        device.on_uncaptured_error(Arc::new(move |error: wgpu::Error| {
            counter.fetch_add(1, Ordering::SeqCst);
            let message = error.to_string();
            // Each distinct message once; a flood of different ones is bounded.
            let first = {
                let mut seen = seen.lock().unwrap_or_else(PoisonError::into_inner);
                let first = seen.len() < MAX_DISTINCT_ERRORS && !seen.contains(&message);
                if first {
                    seen.push(message.clone());
                }
                first
            };
            if first {
                log::error!("wgpu validation/device error: {message}");
                if to_stderr {
                    eprintln!("wgpu validation/device error: {message}");
                }
            }
        }));
        Self {
            device,
            queue,
            info,
            timestamps,
            errors,
        }
    }

    /// Number of uncaptured wgpu errors (validation or device) since the device was created.
    /// Each distinct message was also logged once (and printed to stderr by [`new`](Self::new)).
    /// A run that must be clean checks this is 0.
    pub fn error_count(&self) -> usize {
        self.errors.load(Ordering::SeqCst)
    }

    /// Blocks until the GPU has finished all submitted work.
    pub fn wait(&self) {
        let _ = self.device.poll(wgpu::PollType::wait_indefinitely());
    }

    /// Render target that can also be sampled, copied from and read back.
    pub fn target(&self, label: &str, w: u32, h: u32) -> wgpu::Texture {
        self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC
                | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        })
    }

    /// A backdrop that a capture thread fills with `write_texture` (any 8-bit format; the
    /// shaders sample it, so BGRA captures work without a swizzle).
    pub fn backdrop_texture(
        &self,
        label: &str,
        w: u32,
        h: u32,
        format: wgpu::TextureFormat,
    ) -> wgpu::Texture {
        self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_DST
                | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        })
    }

    /// A [`target`](Self::target) texture filled with `rgba`, tightly packed rows of `w * 4`
    /// bytes. The colour is taken as it is (no conversion); alpha is whatever the caller wrote.
    pub fn upload_rgba8(&self, label: &str, rgba: &[u8], w: u32, h: u32) -> wgpu::Texture {
        let tex = self.target(label, w, h);
        self.queue.write_texture(
            tex.as_image_copy(),
            rgba,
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
        tex
    }

    /// Reads a whole RGBA8 texture back to tightly packed bytes.
    pub fn read_rgba8(&self, tex: &wgpu::Texture) -> Vec<u8> {
        let (w, h) = (tex.width(), tex.height());
        let padded = (w * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("readback"),
            size: u64::from(padded) * u64::from(h),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        encoder.copy_texture_to_buffer(
            tex.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded),
                    rows_per_image: Some(h),
                },
            },
            wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
        );
        self.queue.submit([encoder.finish()]);
        buffer.slice(..).map_async(wgpu::MapMode::Read, |r| {
            r.expect("map readback buffer");
        });
        self.wait();

        let mapped = buffer
            .slice(..)
            .get_mapped_range()
            .expect("mapped range of readback buffer");
        let mut out = Vec::with_capacity((w * h * 4) as usize);
        for row in mapped.chunks(padded as usize).take(h as usize) {
            out.extend_from_slice(&row[..(w * 4) as usize]);
        }
        drop(mapped);
        buffer.unmap();
        out
    }
}

/// Records a copy of the whole of `src` into `dst`. Both must have the same size and format.
pub fn copy_full(encoder: &mut wgpu::CommandEncoder, src: &wgpu::Texture, dst: &wgpu::Texture) {
    encoder.copy_texture_to_texture(
        src.as_image_copy(),
        dst.as_image_copy(),
        wgpu::Extent3d {
            width: src.width(),
            height: src.height(),
            depth_or_array_layers: 1,
        },
    );
}

/// Timestamp writes for pass number `slot` of a frame whose first query index is `ts.1`.
pub fn timestamp_writes<'a>(
    ts: Option<(&'a wgpu::QuerySet, u32)>,
    slot: u32,
) -> Option<wgpu::RenderPassTimestampWrites<'a>> {
    ts.map(|(query_set, base)| wgpu::RenderPassTimestampWrites {
        query_set,
        beginning_of_pass_write_index: Some(base + slot * 2),
        end_of_pass_write_index: Some(base + slot * 2 + 1),
    })
}

/// Bind group layout shared by the blur and glass passes: uniforms, sampler, one texture.
pub fn pass_bind_group_layout(device: &wgpu::Device, label: &str) -> wgpu::BindGroupLayout {
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some(label),
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 1,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 2,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
        ],
    })
}

/// Bilinear sampler that clamps to the edge texel, the one every pass of the library samples with.
pub fn clamp_linear_sampler(device: &wgpu::Device) -> wgpu::Sampler {
    device.create_sampler(&wgpu::SamplerDescriptor {
        label: Some("clamp linear"),
        address_mode_u: wgpu::AddressMode::ClampToEdge,
        address_mode_v: wgpu::AddressMode::ClampToEdge,
        address_mode_w: wgpu::AddressMode::ClampToEdge,
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        ..Default::default()
    })
}

/// A pipeline with a fullscreen-triangle vertex stage and one colour target of [`FORMAT`].
/// The shader module must have the entry points `vert_main` and `frag_main`; `blend` is the
/// blend state of the target (`None` overwrites).
pub fn fullscreen_pipeline(
    device: &wgpu::Device,
    label: &str,
    module: &wgpu::ShaderModule,
    layout: &wgpu::BindGroupLayout,
    blend: Option<wgpu::BlendState>,
) -> wgpu::RenderPipeline {
    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some(label),
        bind_group_layouts: &[Some(layout)],
        immediate_size: 0,
    });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(label),
        layout: Some(&pipeline_layout),
        vertex: wgpu::VertexState {
            module,
            entry_point: Some("vert_main"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module,
            entry_point: Some("frag_main"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format: FORMAT,
                blend,
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    })
}

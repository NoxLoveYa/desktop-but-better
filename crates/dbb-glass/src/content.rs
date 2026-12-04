//! Content drawing for the glass layer scene: rounded-rect quads (solid or gradient fill,
//! optional RGBA image, opacity) and the blit that copies a backdrop texture into a target.
//!
//! Both pipelines draw one full-target triangle (the `vert_main` style of the glass pass)
//! and a scissor limits each draw. Group 0 is a [`View`] (which part of the canvas the
//! destination holds), group 1 is the per-item data. Everything is premultiplied alpha in
//! gamma space; quads blend with src-over, the blit writes as-is.
//!
//! Pure drawing blocks: no scene, no planning. The scene owns the bind groups and calls
//! [`ContentPipeline::draw`] and [`BlitPipeline::draw`] inside a render pass it began.

use std::fmt;

use wgpu::util::DeviceExt;

use crate::gpu::{clamp_linear_sampler, pass_bind_group_layout, Rect, FORMAT};

/// Bytes of the `View` uniform.
pub const VIEW_UNIFORM_SIZE: u64 = 16;
/// Bytes of the `Quad` uniform.
pub const QUAD_UNIFORM_SIZE: u64 = 80;

// ---------------------------------------------------------------------------------------
// Geometry helpers
// ---------------------------------------------------------------------------------------

/// What a destination texture holds: its top-left pixel sits at canvas pixel `origin`.
/// The Composite target is the canvas (`origin` 0); the Layer target sits at its window
/// position, and the work texture is canvas-sized.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct View {
    pub origin: [i32; 2],
    pub size: [u32; 2],
}

impl View {
    /// Uniform layout (16 bytes): `[origin.x, origin.y, size.w, size.h]` as f32.
    pub fn pack(&self) -> [f32; 4] {
        [
            self.origin[0] as f32,
            self.origin[1] as f32,
            self.size[0] as f32,
            self.size[1] as f32,
        ]
    }

    /// Canvas-pixel `bounds` clipped to this destination, as a scissor rect in destination
    /// pixels (`x, y, w, h`). `None` when nothing is left, so the caller skips the draw.
    pub fn scissor(&self, bounds: Rect) -> Option<[u32; 4]> {
        let x0 = i64::from(bounds.x).max(i64::from(self.origin[0]));
        let y0 = i64::from(bounds.y).max(i64::from(self.origin[1]));
        let x1 = (i64::from(bounds.x) + i64::from(bounds.w))
            .min(i64::from(self.origin[0]) + i64::from(self.size[0]));
        let y1 = (i64::from(bounds.y) + i64::from(bounds.h))
            .min(i64::from(self.origin[1]) + i64::from(self.size[1]));
        if x1 <= x0 || y1 <= y0 {
            return None;
        }
        Some([
            (x0 - i64::from(self.origin[0])) as u32,
            (y0 - i64::from(self.origin[1])) as u32,
            (x1 - x0) as u32,
            (y1 - y0) as u32,
        ])
    }
}

/// Integer canvas bounds of a float rect `[x, y, w, h]`, the one rule for every quad and
/// content item (`RectF` rects go through it too): `floor(x)..ceil(x + w)` by
/// `floor(y)..ceil(y + h)`. The shader's coverage is `saturate(0.5 - d)`, so no pixel outside
/// this box is touched.
///
/// A rect without area is empty (`w == h == 0`, at the floored origin): a zero or negative
/// width or height. So is a rect with a NaN or infinite value (at the origin). Such a quad
/// draws nothing (`QuadParams::pack` zeroes the size of a non-finite rect, the shader
/// returns early on a zero size) and causes no dependency, wherever it sits: a zero-width
/// rect at a fractional x would otherwise cover half of one pixel column.
pub fn quad_bounds(rect: [f32; 4]) -> Rect {
    let [x, y, w, h] = rect;
    if !rect.iter().all(|v| v.is_finite()) {
        return Rect {
            x: 0,
            y: 0,
            w: 0,
            h: 0,
        };
    }
    // Float to int casts saturate, so absurd rects stay finite.
    let origin = Rect {
        x: x.floor() as i32,
        y: y.floor() as i32,
        w: 0,
        h: 0,
    };
    if !(w > 0.0 && h > 0.0) {
        return origin;
    }
    let extent = |end: f32, start: i32| {
        (i64::from(end.ceil() as i32) - i64::from(start)).clamp(0, i64::from(u32::MAX)) as u32
    };
    Rect {
        w: extent(x + w, origin.x),
        h: extent(y + h, origin.y),
        ..origin
    }
}

// ---------------------------------------------------------------------------------------
// Quad description and packing
// ---------------------------------------------------------------------------------------

/// Colours are straight alpha, gamma space, 0..1; packed premultiplied.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Fill {
    Solid([f32; 4]),
    /// Linear gradient; `start` and `end` are in item-local pixels (relative to the rect's
    /// top-left). A zero-length axis gives `from`.
    Linear {
        from: [f32; 4],
        to: [f32; 4],
        start: [f32; 2],
        end: [f32; 2],
    },
}

/// Everything the shader needs for one quad except the image (see [`QuadBinding`]).
/// Pixel = image texel (white without an image) * fill * coverage * opacity.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct QuadParams {
    /// Canvas pixels: x, y, width, height. Edges are anti-aliased.
    pub rect: [f32; 4],
    /// Also clips the image. Clamped to half the shorter side by the shader.
    pub corner_radius_px: f32,
    /// `Solid(white)` for an untinted image.
    pub fill: Fill,
    pub opacity: f32,
}

fn premultiplied(colour: [f32; 4]) -> [f32; 4] {
    let a = colour[3].clamp(0.0, 1.0);
    [
        colour[0].clamp(0.0, 1.0) * a,
        colour[1].clamp(0.0, 1.0) * a,
        colour[2].clamp(0.0, 1.0) * a,
        a,
    ]
}

impl QuadParams {
    /// Uniform layout (80 bytes, five vec4):
    ///
    /// | vec4 | contents |
    /// | --- | --- |
    /// | 0 `rect` | x, y, w, h (canvas px) |
    /// | 1 `shape` | corner radius (px), opacity (0..1), has_image (0 or 1), unused |
    /// | 2 `colour_a` | premultiplied start colour |
    /// | 3 `colour_b` | premultiplied end colour (equals `colour_a` for `Solid`) |
    /// | 4 `gradient` | start xy, end xy (item-local px); zero for `Solid` |
    pub fn pack(&self, has_image: bool) -> [f32; 20] {
        let (a, b, axis) = match self.fill {
            Fill::Solid(c) => (premultiplied(c), premultiplied(c), [0.0; 4]),
            Fill::Linear {
                from,
                to,
                start,
                end,
            } => (
                premultiplied(from),
                premultiplied(to),
                [start[0], start[1], end[0], end[1]],
            ),
        };
        let mut data = [0.0f32; 20];
        // A rect with a NaN or infinite value draws nothing (zero size, like its bounds).
        let rect = if self.rect.iter().all(|v| v.is_finite()) {
            self.rect
        } else {
            [0.0; 4]
        };
        data[0..4].copy_from_slice(&rect);
        data[4] = self.corner_radius_px.max(0.0);
        data[5] = self.opacity.clamp(0.0, 1.0);
        data[6] = if has_image { 1.0 } else { 0.0 };
        data[8..12].copy_from_slice(&a);
        data[12..16].copy_from_slice(&b);
        data[16..20].copy_from_slice(&axis);
        data
    }

    pub fn bounds(&self) -> Rect {
        quad_bounds(self.rect)
    }
}

// ---------------------------------------------------------------------------------------
// Images
// ---------------------------------------------------------------------------------------

/// Alpha convention of an uploaded RGBA8 buffer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Alpha {
    Straight,
    Premultiplied,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImageError {
    /// Width or height is 0.
    Empty,
    /// The buffer is not `w * h * 4` bytes.
    WrongLength { expected: usize, got: usize },
}

impl fmt::Display for ImageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => write!(f, "image has no pixels"),
            Self::WrongLength { expected, got } => {
                write!(f, "image buffer has {got} bytes, expected {expected}")
            }
        }
    }
}

impl std::error::Error for ImageError {}

/// Straight-alpha RGBA8 to premultiplied, rounding to nearest: `round(c * a / 255)`.
pub fn premultiply_rgba8(rgba: &[u8]) -> Vec<u8> {
    rgba.as_chunks::<4>()
        .0
        .iter()
        .flat_map(|px| {
            let a = u32::from(px[3]);
            let mul = |c: u8| ((u32::from(c) * a + 127) / 255) as u8;
            [mul(px[0]), mul(px[1]), mul(px[2]), px[3]]
        })
        .collect()
}

/// An RGBA image in an `Rgba8Unorm` texture, premultiplied, without mipmaps.
pub struct ContentImage {
    texture: wgpu::Texture,
    view: wgpu::TextureView,
}

impl ContentImage {
    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        label: &str,
        rgba: &[u8],
        w: u32,
        h: u32,
        alpha: Alpha,
    ) -> Result<Self, ImageError> {
        if w == 0 || h == 0 {
            return Err(ImageError::Empty);
        }
        let expected = w as usize * h as usize * 4;
        if rgba.len() != expected {
            return Err(ImageError::WrongLength {
                expected,
                got: rgba.len(),
            });
        }
        let premultiplied;
        let bytes = match alpha {
            Alpha::Straight => {
                premultiplied = premultiply_rgba8(rgba);
                &premultiplied[..]
            }
            Alpha::Premultiplied => rgba,
        };
        let texture = device.create_texture_with_data(
            queue,
            &wgpu::TextureDescriptor {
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
                usage: wgpu::TextureUsages::TEXTURE_BINDING
                    | wgpu::TextureUsages::COPY_DST
                    | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            },
            wgpu::util::TextureDataOrder::LayerMajor,
            bytes,
        );
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        Ok(Self { texture, view })
    }

    pub fn texture(&self) -> &wgpu::Texture {
        &self.texture
    }

    pub fn size(&self) -> [u32; 2] {
        [self.texture.width(), self.texture.height()]
    }
}

// ---------------------------------------------------------------------------------------
// Bindings
// ---------------------------------------------------------------------------------------

/// Group 0 of both pipelines: the destination's [`View`] in a 16-byte uniform. One per
/// destination texture, owned by the scene. Works with either pipeline.
pub struct ViewBinding {
    view: View,
    uniforms: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
}

impl ViewBinding {
    pub fn new(content: &ContentPipeline, device: &wgpu::Device, view: View) -> Self {
        let uniforms = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("content view"),
            contents: bytemuck::cast_slice(&view.pack()),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("content view"),
            layout: &content.view_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: uniforms.as_entire_binding(),
            }],
        });
        Self {
            view,
            uniforms,
            bind_group,
        }
    }

    pub fn view(&self) -> View {
        self.view
    }

    /// One small buffer write; does nothing when the view is unchanged.
    pub fn set_view(&mut self, queue: &wgpu::Queue, view: View) {
        if view != self.view {
            self.view = view;
            queue.write_buffer(&self.uniforms, 0, bytemuck::cast_slice(&view.pack()));
        }
    }
}

/// Group 1 of the content pipeline: the quad uniform, the sampler and the image (or the
/// shared 1x1 white texture). A scene item owns one per destination it is drawn into, or
/// shares one when the destinations are equal.
pub struct QuadBinding {
    uniforms: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
    textured: bool,
}

impl QuadBinding {
    pub fn has_image(&self) -> bool {
        self.textured
    }

    /// One small buffer write. The image flag is the one this binding was built with.
    pub fn write(&self, queue: &wgpu::Queue, params: &QuadParams) {
        queue.write_buffer(
            &self.uniforms,
            0,
            bytemuck::cast_slice(&params.pack(self.textured)),
        );
    }

    /// Swaps the image: a new bind group, the same uniform buffer. The caller then calls
    /// `write` again, because the image flag may have changed.
    pub fn set_image(
        &mut self,
        content: &ContentPipeline,
        device: &wgpu::Device,
        image: Option<&ContentImage>,
    ) {
        self.textured = image.is_some();
        self.bind_group = content.quad_bind_group(device, &self.uniforms, image);
    }
}

// ---------------------------------------------------------------------------------------
// Pipelines
// ---------------------------------------------------------------------------------------

fn view_bind_group_layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("content view layout"),
        entries: &[wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        }],
    })
}

/// A fullscreen-triangle pipeline with two bind groups and one `FORMAT` colour target.
fn two_group_pipeline(
    device: &wgpu::Device,
    label: &str,
    module: &wgpu::ShaderModule,
    layouts: [&wgpu::BindGroupLayout; 2],
    blend: Option<wgpu::BlendState>,
) -> wgpu::RenderPipeline {
    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some(label),
        bind_group_layouts: &[Some(layouts[0]), Some(layouts[1])],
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

fn set_scissor(pass: &mut wgpu::RenderPass<'_>, scissor: [u32; 4]) {
    pass.set_scissor_rect(scissor[0], scissor[1], scissor[2], scissor[3]);
}

/// Draws [`QuadParams`] items: premultiplied src-over onto a `FORMAT` target.
#[derive(Clone)]
pub struct ContentPipeline {
    view_layout: wgpu::BindGroupLayout,
    quad_layout: wgpu::BindGroupLayout,
    pipeline: wgpu::RenderPipeline,
    sampler: wgpu::Sampler,
    /// Shared 1x1 white texture bound when a quad has no image.
    white: wgpu::TextureView,
}

impl ContentPipeline {
    /// The queue is only used once, to fill the shared 1x1 white texture.
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("content"),
            source: wgpu::ShaderSource::Wgsl(include_str!("../shaders/content.wgsl").into()),
        });
        let view_layout = view_bind_group_layout(device);
        let quad_layout = pass_bind_group_layout(device, "content quad layout");
        let over = wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::One,
            dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
            operation: wgpu::BlendOperation::Add,
        };
        let pipeline = two_group_pipeline(
            device,
            "content",
            &module,
            [&view_layout, &quad_layout],
            Some(wgpu::BlendState {
                color: over,
                alpha: over,
            }),
        );
        let white = device
            .create_texture_with_data(
                queue,
                &wgpu::TextureDescriptor {
                    label: Some("content white 1x1"),
                    size: wgpu::Extent3d {
                        width: 1,
                        height: 1,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: FORMAT,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                },
                wgpu::util::TextureDataOrder::LayerMajor,
                &[255, 255, 255, 255],
            )
            .create_view(&wgpu::TextureViewDescriptor::default());
        Self {
            view_layout,
            quad_layout,
            pipeline,
            sampler: clamp_linear_sampler(device),
            white,
        }
    }

    fn quad_bind_group(
        &self,
        device: &wgpu::Device,
        uniforms: &wgpu::Buffer,
        image: Option<&ContentImage>,
    ) -> wgpu::BindGroup {
        let view = image.map_or(&self.white, |i| &i.view);
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("content quad"),
            layout: &self.quad_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uniforms.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(view),
                },
            ],
        })
    }

    /// A zeroed quad uniform (draws nothing until `QuadBinding::write`) bound to `image`,
    /// or to the white texture for `None`.
    pub fn quad_binding(&self, device: &wgpu::Device, image: Option<&ContentImage>) -> QuadBinding {
        let uniforms = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("content quad"),
            size: QUAD_UNIFORM_SIZE,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bind_group = self.quad_bind_group(device, &uniforms, image);
        QuadBinding {
            uniforms,
            bind_group,
            textured: image.is_some(),
        }
    }

    /// Records one quad draw into `pass`, whose target is the destination described by
    /// `view`. `bounds` is in canvas pixels (see [`quad_bounds`]; intersect it with any
    /// work region first). The scissor is `bounds` clipped to the destination, so a quad
    /// that sticks out of the target is clipped, never a wgpu error. Returns false, and
    /// records nothing, when no pixel is left. Sets the pipeline, both bind groups and the
    /// scissor; the pass keeps no other state from this call.
    pub fn draw(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        view: &ViewBinding,
        quad: &QuadBinding,
        bounds: Rect,
    ) -> bool {
        let Some(scissor) = view.view.scissor(bounds) else {
            return false;
        };
        set_scissor(pass, scissor);
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &view.bind_group, &[]);
        pass.set_bind_group(1, &quad.bind_group, &[]);
        pass.draw(0..3, 0..1);
        true
    }
}

/// The source of a blit: a texture of any 8-bit format, read with `textureLoad`.
pub struct BlitBinding {
    bind_group: wgpu::BindGroup,
}

/// Copies a backdrop texture into a `FORMAT` target pixel for pixel, alpha forced to 1.
/// Exact for any 8-bit source format (a `Bgra8Unorm` capture included).
#[derive(Clone)]
pub struct BlitPipeline {
    source_layout: wgpu::BindGroupLayout,
    pipeline: wgpu::RenderPipeline,
}

impl BlitPipeline {
    /// Shares the view layout of `content`, so one [`ViewBinding`] serves both pipelines.
    pub fn new(device: &wgpu::Device, content: &ContentPipeline) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("blit"),
            source: wgpu::ShaderSource::Wgsl(include_str!("../shaders/blit.wgsl").into()),
        });
        let source_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("blit source layout"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: false },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            }],
        });
        let pipeline = two_group_pipeline(
            device,
            "blit",
            &module,
            [&content.view_layout, &source_layout],
            None,
        );
        Self {
            source_layout,
            pipeline,
        }
    }

    pub fn bind(&self, device: &wgpu::Device, source: &wgpu::TextureView) -> BlitBinding {
        BlitBinding {
            bind_group: device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("blit source"),
                layout: &self.source_layout,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(source),
                }],
            }),
        }
    }

    /// Records one blit into `pass`: destination pixel `p` receives source pixel
    /// `p + view.origin`, so the source must cover every pixel of `bounds` (canvas
    /// pixels) that survives the clip against the destination. Same clipping and return
    /// value as [`ContentPipeline::draw`].
    pub fn draw(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        view: &ViewBinding,
        source: &BlitBinding,
        bounds: Rect,
    ) -> bool {
        let Some(scissor) = view.view.scissor(bounds) else {
            return false;
        };
        set_scissor(pass, scissor);
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &view.bind_group, &[]);
        pass.set_bind_group(1, &source.bind_group, &[]);
        pass.draw(0..3, 0..1);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scissor_clips_to_destination() {
        let view = View {
            origin: [100, 50],
            size: [64, 32],
        };
        let b = |x, y, w, h| Rect { x, y, w, h };
        assert_eq!(view.scissor(b(100, 50, 64, 32)), Some([0, 0, 64, 32]));
        assert_eq!(view.scissor(b(90, 40, 20, 20)), Some([0, 0, 10, 10]));
        assert_eq!(view.scissor(b(150, 70, 100, 100)), Some([50, 20, 14, 12]));
        assert_eq!(view.scissor(b(164, 50, 10, 10)), None);
        assert_eq!(view.scissor(b(0, 0, 100, 100)), None);
        assert_eq!(view.scissor(b(110, 60, 0, 5)), None);
    }

    #[test]
    fn quad_bounds_floor_and_ceil() {
        assert_eq!(
            quad_bounds([10.5, 3.0, 4.0, 2.25]),
            Rect {
                x: 10,
                y: 3,
                w: 5,
                h: 3
            }
        );
        assert_eq!(
            quad_bounds([-2.5, -0.5, 1.0, 1.0]),
            Rect {
                x: -3,
                y: -1,
                w: 2,
                h: 2
            }
        );
        // Same results for the RectF of the scene (10.25 + 20.5 = 30.75 -> 31).
        assert_eq!(
            quad_bounds([10.25, 5.0, 20.5, 3.0]),
            Rect {
                x: 10,
                y: 5,
                w: 21,
                h: 3
            }
        );
    }

    #[test]
    fn quad_bounds_without_area_are_empty() {
        let empty = |rect: [f32; 4]| {
            let r = quad_bounds(rect);
            (r.w, r.h)
        };
        // Zero width or height, also at a fractional position (the old rule gave a column).
        assert_eq!(empty([10.5, 3.0, 0.0, 5.0]), (0, 0));
        assert_eq!(empty([10.0, 3.5, 5.0, 0.0]), (0, 0));
        // Negative size.
        assert_eq!(empty([10.0, 3.0, -4.0, 5.0]), (0, 0));
        assert_eq!(empty([-2.5, -0.5, 1.0, -4.0]), (0, 0));
        // NaN or infinity anywhere is empty, never a huge draw.
        for rect in [
            [f32::NAN, 0.0, 1.0, 1.0],
            [0.0, f32::NAN, 1.0, 1.0],
            [0.0, 0.0, f32::NAN, 1.0],
            [0.0, 0.0, 1.0, f32::NAN],
            [0.0, 0.0, f32::INFINITY, 1.0],
            [f32::NEG_INFINITY, 0.0, 1.0, 1.0],
        ] {
            assert_eq!(empty(rect), (0, 0), "{rect:?}");
            // And it packs to a zero size, so the shader draws nothing either.
            let q = QuadParams {
                rect,
                corner_radius_px: 0.0,
                fill: Fill::Solid([1.0; 4]),
                opacity: 1.0,
            };
            assert_eq!(q.pack(false)[0..4], [0.0; 4], "{rect:?}");
        }
        // A rect with area is not.
        assert_eq!(empty([10.5, 3.0, 0.01, 5.0]), (1, 5));
    }

    #[test]
    fn premultiply_rounds_to_nearest() {
        let out = premultiply_rgba8(&[255, 128, 1, 128, 200, 100, 50, 0, 10, 20, 30, 255]);
        assert_eq!(out, [128, 64, 1, 128, 0, 0, 0, 0, 10, 20, 30, 255]);
    }

    #[test]
    fn quad_pack_layout() {
        let q = QuadParams {
            rect: [1.0, 2.0, 3.0, 4.0],
            corner_radius_px: 5.0,
            fill: Fill::Linear {
                from: [1.0, 0.5, 0.0, 0.5],
                to: [0.0, 0.0, 1.0, 1.0],
                start: [6.0, 7.0],
                end: [8.0, 9.0],
            },
            opacity: 2.0,
        };
        let p = q.pack(true);
        assert_eq!(&p[0..4], &[1.0, 2.0, 3.0, 4.0]);
        assert_eq!(&p[4..8], &[5.0, 1.0, 1.0, 0.0]);
        assert_eq!(&p[8..12], &[0.5, 0.25, 0.0, 0.5]);
        assert_eq!(&p[12..16], &[0.0, 0.0, 1.0, 1.0]);
        assert_eq!(&p[16..20], &[6.0, 7.0, 8.0, 9.0]);
        let s = QuadParams {
            fill: Fill::Solid([0.2, 0.4, 0.6, 1.0]),
            ..q
        }
        .pack(false);
        assert_eq!(&s[8..12], &s[12..16]);
        assert_eq!(&s[16..20], &[0.0; 4]);
        assert_eq!(s[6], 0.0);
    }
}

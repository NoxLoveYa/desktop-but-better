//! RGBA images for the content pipeline: alpha conventions, premultiplying, the GPU texture.

use std::fmt;

use wgpu::util::DeviceExt;

use crate::gpu::FORMAT;

/// Alpha convention of an uploaded RGBA8 buffer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Alpha {
    /// Colour is independent of alpha (what image decoders and CPU rasterisers produce). The
    /// library premultiplies it on upload.
    Straight,
    /// Colour is already multiplied by alpha; uploaded as it is.
    Premultiplied,
}

/// Why an image upload was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ImageError {
    /// Width or height is 0.
    Empty,
    /// The buffer is not `w * h * 4` bytes.
    WrongLength {
        /// `w * h * 4`.
        expected: usize,
        /// The length of the buffer that was given.
        got: usize,
    },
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
    pub(super) view: wgpu::TextureView,
}

impl ContentImage {
    /// Uploads `rgba` (`w * h * 4` bytes, tightly packed rows) as a premultiplied texture,
    /// premultiplying it first when `alpha` is [`Alpha::Straight`].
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

    /// The texture holding the premultiplied pixels.
    pub fn texture(&self) -> &wgpu::Texture {
        &self.texture
    }

    /// Width and height in px.
    pub fn size(&self) -> [u32; 2] {
        [self.texture.width(), self.texture.height()]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn premultiply_rounds_to_nearest() {
        let out = premultiply_rgba8(&[255, 128, 1, 128, 200, 100, 50, 0, 10, 20, 30, 255]);
        assert_eq!(out, [128, 64, 1, 128, 0, 0, 0, 0, 10, 20, 30, 255]);
    }
}

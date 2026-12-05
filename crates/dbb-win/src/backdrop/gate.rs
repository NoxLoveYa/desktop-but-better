//! [`ChangeGate`]: does a capture frame show new pixels?
//!
//! The capture's dirty report is no help when an app behind the mirror redraws elsewhere: DWM updates
//! the whole thumbnail and the report covers all of it, though the pixels in the region did not change
//! (an Electron window with a spinner outside the region: a frame for every compositor frame, none of
//! them different). The gate reduces each frame on the GPU and compares what is left with the frame
//! last published:
//!
//! 1. the frame is copied into a scratch texture with a mip chain, `GenerateMips` fills it;
//! 2. one coarse mip ([`MIP_LEVEL`]: the region at 1/8 of its size, a few thousand texels) is copied
//!    to a staging texture and mapped, on the capture thread (the UI thread is never involved);
//! 3. the texels are compared with those of the last published frame: no channel apart by more than
//!    [`TOLERANCE`] levels means the same picture, and the frame is dropped like a clean one.
//!
//! The comparison is against the last *published* frame, not the one before: a slow fade is shown as
//! soon as it has moved by more than the tolerance, so what the glass shows is never more than that
//! far from what is behind it. (A first version hashed the texels quantised to 6 bits; on a real
//! desktop texels that sit on a quantisation edge flipped by one level all the time and one frame in
//! five still got through.)

use windows::Win32::Graphics::{
    Direct3D11::{
        ID3D11ShaderResourceView, ID3D11Texture2D, D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE, D3D11_BOX,
        D3D11_CPU_ACCESS_READ, D3D11_MAPPED_SUBRESOURCE, D3D11_MAP_READ, D3D11_RESOURCE_MISC_GENERATE_MIPS,
        D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT, D3D11_USAGE_STAGING,
    },
    Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC},
};

use super::{capture::D3d, geometry::Region};

/// The mip the frame is compared at: 1/8 of the region's size in each direction (an 822 x 111 region
/// gives 102 x 13 texels).
pub const MIP_LEVEL: u32 = 3;

/// The most a colour channel of a texel may differ (in levels of 255) for two frames to count as the
/// same picture. A pixel of full contrast that changes alone moves its texel at level 3 by 4 levels, so
/// it is seen.
pub const TOLERANCE: u8 = 3;

/// The mip level used for a region of `w` x `h`: [`MIP_LEVEL`], fewer when the region is too small
/// to have that many levels.
pub fn level_for(w: u32, h: u32) -> u32 {
    let smallest = w.min(h).max(1);
    MIP_LEVEL.min(smallest.ilog2())
}

/// The size of mip `level` of a `w` x `h` texture (at least 1 x 1).
pub fn mip_size(w: u32, h: u32, level: u32) -> (u32, u32) {
    ((w >> level).max(1), (h >> level).max(1))
}

/// What a frame was reduced to, for which region.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Seen {
    /// The region the frame was tagged with.
    pub region: Region,
    /// The texels of the mip, BGRA, rows packed.
    pub texels: Vec<u8>,
}

impl Seen {
    /// The same picture: the same region, and no colour channel of any texel apart by more than
    /// [`TOLERANCE`]. The alpha channel is left out (the frame's alpha is forced opaque on its way to the glass).
    pub fn same_picture(&self, other: &Seen) -> bool {
        self.region == other.region
            && self.texels.len() == other.texels.len()
            && self
                .texels
                .as_chunks::<4>()
                .0
                .iter()
                .zip(other.texels.as_chunks::<4>().0)
                .all(|(a, b)| a[..3].iter().zip(&b[..3]).all(|(x, y)| x.abs_diff(*y) <= TOLERANCE))
    }
}

/// Packs `h` rows of `w` BGRA texels that are `pitch` bytes apart.
fn pack(data: &[u8], pitch: usize, w: usize, h: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(w * h * 4);
    for row in data.chunks(pitch).take(h) {
        out.extend_from_slice(&row[..(w * 4).min(row.len())]);
    }
    out
}

/// The GPU side: a scratch texture with mips, a staging texture for one of them.
pub struct ChangeGate {
    size: (u32, u32),
    level: u32,
    scratch: ID3D11Texture2D,
    view: ID3D11ShaderResourceView,
    staging: ID3D11Texture2D,
    mip: (u32, u32),
}

impl ChangeGate {
    /// A gate for frames of `w` x `h` on the capture device. `None` when the device refuses a texture.
    pub fn new(d3d: &D3d, w: u32, h: u32) -> Option<Self> {
        if w == 0 || h == 0 {
            return None;
        }
        let level = level_for(w, h);
        let sample = DXGI_SAMPLE_DESC { Count: 1, Quality: 0 };
        let scratch_desc = D3D11_TEXTURE2D_DESC {
            Width: w,
            Height: h,
            MipLevels: level + 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: sample,
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_RENDER_TARGET.0) as u32,
            MiscFlags: D3D11_RESOURCE_MISC_GENERATE_MIPS.0 as u32,
            ..Default::default()
        };
        let mip = mip_size(w, h, level);
        let staging_desc = D3D11_TEXTURE2D_DESC {
            Width: mip.0,
            Height: mip.1,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: sample,
            Usage: D3D11_USAGE_STAGING,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            ..Default::default()
        };
        let (mut scratch, mut staging, mut view) = (None, None, None);
        // SAFETY: the descriptions are valid and the out pointers live locals.
        unsafe {
            d3d.device.CreateTexture2D(&scratch_desc, None, Some(&mut scratch)).ok()?;
            d3d.device.CreateTexture2D(&staging_desc, None, Some(&mut staging)).ok()?;
        }
        let (scratch, staging): (ID3D11Texture2D, ID3D11Texture2D) = (scratch?, staging?);
        // SAFETY: `scratch` is a live texture made with the shader resource bind flag.
        unsafe { d3d.device.CreateShaderResourceView(&scratch, None, Some(&mut view)).ok()? };
        Some(Self { size: (w, h), level, scratch, view: view?, staging, mip })
    }

    /// The frame size the gate was made for.
    pub fn size(&self) -> (u32, u32) {
        self.size
    }

    /// The reduced picture of `texture` (a frame of [`size`](Self::size) on the same device), tagged
    /// `region`. Blocks until the GPU has made the mip: call it on the capture thread. `None` when the
    /// device refuses the copy or the map.
    pub fn probe(&self, d3d: &D3d, texture: &ID3D11Texture2D, region: Region) -> Option<Seen> {
        let full = D3D11_BOX { left: 0, top: 0, front: 0, right: self.size.0, bottom: self.size.1, back: 1 };
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        // SAFETY: the box lies inside both textures (same size); the subresource numbers are inside the
        // chains; `mapped` is a live local; the staging texture is unmapped before it is used again.
        unsafe {
            d3d.context.CopySubresourceRegion(&self.scratch, 0, 0, 0, 0, texture, 0, Some(&full));
            d3d.context.GenerateMips(&self.view);
            d3d.context.CopySubresourceRegion(&self.staging, 0, 0, 0, 0, &self.scratch, self.level, None);
            d3d.context.Map(&self.staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped)).ok()?;
        }
        let (w, h) = (self.mip.0 as usize, self.mip.1 as usize);
        let pitch = mapped.RowPitch as usize;
        // SAFETY: the mapped surface is `h` rows of `RowPitch` bytes, valid until `Unmap`.
        let data = unsafe { std::slice::from_raw_parts(mapped.pData as *const u8, pitch * h) };
        let texels = pack(data, pitch, w, h);
        // SAFETY: mapped above; `data` is no longer used.
        unsafe { d3d.context.Unmap(&self.staging, 0) };
        Some(Seen { region, texels })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Graphics::Direct3D11::D3D11_SUBRESOURCE_DATA;

    fn region() -> Region {
        Region { x: 1, y: 2, w: 3, h: 4 }
    }

    fn seen(texels: &[u8]) -> Seen {
        Seen { region: region(), texels: texels.to_vec() }
    }

    #[test]
    fn the_level_is_the_constant_for_a_bar_and_smaller_for_a_tiny_region() {
        assert_eq!(level_for(822, 111), MIP_LEVEL);
        assert_eq!(level_for(2580, 57), MIP_LEVEL);
        assert_eq!(level_for(8, 8), 3);
        assert_eq!(level_for(4, 100), 2);
        assert_eq!(level_for(1, 1), 0);
        assert_eq!(level_for(0, 0), 0);
    }

    #[test]
    fn a_mip_is_the_size_shifted_and_never_empty() {
        assert_eq!(mip_size(822, 111, 3), (102, 13));
        assert_eq!(mip_size(2580, 57, 3), (322, 7));
        assert_eq!(mip_size(3, 2, 3), (1, 1));
    }

    #[test]
    fn packing_drops_the_row_padding() {
        // Two rows of two texels, 12 bytes apart (4 bytes of padding).
        let data = [1, 2, 3, 4, 5, 6, 7, 8, 0xEE, 0xEE, 0xEE, 0xEE, 9, 10, 11, 12, 13, 14, 15, 16, 0xEE, 0xEE, 0xEE, 0xEE];
        assert_eq!(pack(&data, 12, 2, 2), vec![1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16]);
    }

    #[test]
    fn equal_texels_and_changes_within_the_tolerance_are_the_same_picture() {
        let a = [10, 20, 30, 255, 200, 100, 50, 255];
        assert!(seen(&a).same_picture(&seen(&a)));
        // Every colour channel off by the tolerance, in both directions; alpha anything.
        let b = [10 + TOLERANCE, 20 - TOLERANCE, 30 + TOLERANCE, 0, 200 - TOLERANCE, 100, 50 + TOLERANCE, 7];
        assert!(seen(&a).same_picture(&seen(&b)));
        assert!(seen(&b).same_picture(&seen(&a)));
    }

    #[test]
    fn one_channel_past_the_tolerance_is_another_picture() {
        let a = [10, 20, 30, 255, 200, 100, 50, 255];
        let mut b = a;
        b[5] += TOLERANCE + 1;
        assert!(!seen(&a).same_picture(&seen(&b)));
        let mut c = a;
        c[0] -= TOLERANCE + 1;
        assert!(!seen(&a).same_picture(&seen(&c)));
    }

    #[test]
    fn another_region_or_another_size_is_another_picture() {
        let a = [1, 2, 3, 255];
        assert!(!seen(&a).same_picture(&Seen { region: Region { x: 9, ..region() }, texels: a.to_vec() }));
        assert!(!seen(&a).same_picture(&seen(&[1, 2, 3, 255, 1, 2, 3, 255])));
    }

    #[test]
    fn a_slow_fade_is_shown_once_it_has_moved_by_more_than_the_tolerance_from_what_was_shown() {
        // The caller keeps the last published picture and compares each frame with it, not with the one before.
        let mut shown = seen(&[100, 100, 100, 255]);
        let mut published = 0;
        for level in 100..=140u8 {
            let frame = seen(&[level, level, level, 255]);
            if !frame.same_picture(&shown) {
                published += 1;
                shown = frame;
            }
        }
        // 40 levels in steps of the tolerance + 1 = 4: 10 frames, never more than TOLERANCE levels off.
        assert_eq!(published, 10);
    }

    /// The GPU half on a real device: the same frame twice is the same picture, a block of 8 x 8 pixels
    /// changed to white is another one wherever it sits, and a one-level drift is not.
    #[test]
    fn the_gpu_reduction_sees_a_block_change_and_ignores_a_repeat() {
        let Ok(d3d) = D3d::new() else {
            eprintln!("no D3D11 hardware device: skipped");
            return;
        };
        let (w, h) = (822u32, 111u32);
        let Some(gate) = ChangeGate::new(&d3d, w, h) else {
            eprintln!("the device refuses the gate textures: skipped");
            return;
        };
        let region = Region { x: 0, y: 0, w, h };
        let make = |block: Option<(u32, u32)>, drift: u8| -> ID3D11Texture2D {
            let mut data = vec![0u8; (w * h * 4) as usize];
            for y in 0..h {
                for x in 0..w {
                    let i = ((y * w + x) * 4) as usize;
                    data[i..i + 4].copy_from_slice(&[(x / 4) as u8, (y * 2) as u8, 90 + drift, 255]);
                    if let Some((bx, by)) = block {
                        if (bx..bx + 8).contains(&x) && (by..by + 8).contains(&y) {
                            data[i..i + 4].copy_from_slice(&[255, 255, 255, 255]);
                        }
                    }
                }
            }
            let desc = D3D11_TEXTURE2D_DESC {
                Width: w,
                Height: h,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Usage: D3D11_USAGE_DEFAULT,
                ..Default::default()
            };
            let init = D3D11_SUBRESOURCE_DATA { pSysMem: data.as_ptr() as *const _, SysMemPitch: w * 4, SysMemSlicePitch: 0 };
            let mut t = None;
            // SAFETY: valid description, initial data alive for the call.
            unsafe { d3d.device.CreateTexture2D(&desc, Some(&init), Some(&mut t)) }.expect("texture");
            t.expect("texture")
        };
        let base = gate.probe(&d3d, &make(None, 0), region).expect("probe");
        assert_eq!(base.texels.len(), 102 * 13 * 4);
        assert!(base.same_picture(&gate.probe(&d3d, &make(None, 0), region).expect("probe")));
        assert!(base.same_picture(&gate.probe(&d3d, &make(None, 1), region).expect("probe")), "one level of drift");
        for at in [(100, 50), (0, 0), (814, 103)] {
            let moved = gate.probe(&d3d, &make(Some(at), 0), region).expect("probe");
            assert!(!base.same_picture(&moved), "a block at {at:?} must be seen");
        }
    }
}

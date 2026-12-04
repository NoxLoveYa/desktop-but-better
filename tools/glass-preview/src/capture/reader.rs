//! `Reader`: copies a rect out of a GPU texture into a CPU buffer. Shared by the snapshot,
//! the frame watcher and the live capture.

use windows::Win32::Graphics::{
    Direct3D11::{
        ID3D11Texture2D, D3D11_BOX, D3D11_CPU_ACCESS_READ, D3D11_MAPPED_SUBRESOURCE,
        D3D11_MAP_READ, D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING,
    },
    Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC},
};

use super::{D3d, Region};

/// Copies a rect out of a GPU texture into a tightly packed BGRA buffer.
#[derive(Default)]
pub(super) struct Reader {
    staging: Option<(ID3D11Texture2D, u32, u32)>,
}

impl Reader {
    /// Blocks until the GPU copy is done: this is the cost that gets measured. `out` is a
    /// buffer to reuse. `None` when the rect is empty or off the monitor.
    pub(super) fn read(
        &mut self,
        d3d: &D3d,
        texture: &ID3D11Texture2D,
        tex_size: (u32, u32),
        r: Region,
        mut out: Vec<u8>,
    ) -> Option<Vec<u8>> {
        let (tw, th) = (tex_size.0 as i32, tex_size.1 as i32);
        // Intersection of the rect with the monitor.
        let (ix0, iy0) = (r.x.max(0), r.y.max(0));
        let (ix1, iy1) = ((r.x + r.w as i32).min(tw), (r.y + r.h as i32).min(th));
        if ix1 <= ix0 || iy1 <= iy0 || r.w == 0 || r.h == 0 {
            return None;
        }
        let (iw, ih) = ((ix1 - ix0) as u32, (iy1 - iy0) as u32);

        if !matches!(&self.staging, Some((_, w, h)) if *w == iw && *h == ih) {
            let desc = D3D11_TEXTURE2D_DESC {
                Width: iw,
                Height: ih,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_STAGING,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                ..Default::default()
            };
            let mut staging = None;
            unsafe { d3d.device.CreateTexture2D(&desc, None, Some(&mut staging)) }.ok()?;
            self.staging = Some((staging?, iw, ih));
        }
        let (staging, _, _) = self.staging.as_ref()?;

        let src_box = D3D11_BOX {
            left: ix0 as u32,
            top: iy0 as u32,
            front: 0,
            right: ix1 as u32,
            bottom: iy1 as u32,
            back: 1,
        };
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        unsafe {
            d3d.context
                .CopySubresourceRegion(staging, 0, 0, 0, 0, texture, 0, Some(&src_box));
            d3d.context
                .Map(staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                .ok()?;
        }

        out.clear();
        out.resize(r.w as usize * r.h as usize * 4, 0);
        let pitch = mapped.RowPitch as usize;
        // Safety: the mapped surface is `ih` rows of `RowPitch` bytes, valid until Unmap.
        let src =
            unsafe { std::slice::from_raw_parts(mapped.pData as *const u8, pitch * ih as usize) };
        for dy in 0..r.h as i32 {
            let sy = (r.y + dy).clamp(iy0, iy1 - 1) - iy0;
            let src_row = &src[sy as usize * pitch..][..iw as usize * 4];
            let dst_row = &mut out[dy as usize * r.w as usize * 4..][..r.w as usize * 4];
            let first = (ix0 - r.x).clamp(0, r.w as i32) as usize;
            let last = (ix1 - r.x).clamp(0, r.w as i32) as usize;
            dst_row[first * 4..last * 4].copy_from_slice(&src_row[..(last - first) * 4]);
            for x in 0..first {
                dst_row[x * 4..x * 4 + 4].copy_from_slice(&src_row[..4]);
            }
            let edge = &src_row[(iw as usize - 1) * 4..iw as usize * 4];
            for x in last..r.w as usize {
                dst_row[x * 4..x * 4 + 4].copy_from_slice(edge);
            }
        }
        unsafe { d3d.context.Unmap(staging, 0) };
        Some(out)
    }
}

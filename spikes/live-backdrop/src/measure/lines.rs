//! Probe readers of the harness: a few single pixels, or the rows and columns of a probe plan,
//! out of one frame texture with one map each (a whole frame is far too slow to copy 280 times a
//! second in a debug build). They sit on the library's capture device (`dbb_win::backdrop::capture`).

use dbb_win::backdrop::capture::{bgra_staging, D3d};
use windows::Win32::Graphics::Direct3D11::{
    ID3D11Texture2D, D3D11_BOX, D3D11_MAPPED_SUBRESOURCE, D3D11_MAP_READ,
};

use super::anim_trace::{ProbePlan, Strip};
/// Reads a few single pixels of a texture with one map: the frame watcher's reader.
#[derive(Default)]
pub struct PixelProbe {
    staging: Option<(ID3D11Texture2D, u32)>,
}

impl PixelProbe {
    /// One `[r, g, b]` per probe point (monitor-local); points off the texture read black.
    pub fn read(
        &mut self,
        d3d: &D3d,
        texture: &ID3D11Texture2D,
        tex_size: (u32, u32),
        points: &[(i32, i32)],
    ) -> Option<Vec<[u8; 3]>> {
        let n = points.len() as u32;
        if n == 0 {
            return Some(Vec::new());
        }
        if !matches!(&self.staging, Some((_, w)) if *w == n) {
            self.staging = Some((bgra_staging(d3d, n, 1)?, n));
        }
        let (staging, _) = self.staging.as_ref()?;
        for (i, &(x, y)) in points.iter().enumerate() {
            if x < 0 || y < 0 || x >= tex_size.0 as i32 || y >= tex_size.1 as i32 {
                continue;
            }
            let src_box = D3D11_BOX {
                left: x as u32,
                top: y as u32,
                front: 0,
                right: x as u32 + 1,
                bottom: y as u32 + 1,
                back: 1,
            };
            unsafe {
                d3d.context.CopySubresourceRegion(
                    staging,
                    0,
                    i as u32,
                    0,
                    0,
                    texture,
                    0,
                    Some(&src_box),
                );
            }
        }
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        unsafe {
            d3d.context
                .Map(staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                .ok()?;
        }
        // Safety: one row of `n` BGRA pixels, valid until Unmap.
        let row = unsafe { std::slice::from_raw_parts(mapped.pData as *const u8, n as usize * 4) };
        let out = row
            .as_chunks::<4>()
            .0
            .iter()
            .map(|p| [p[2], p[1], p[0]])
            .collect();
        unsafe { d3d.context.Unmap(staging, 0) };
        Some(out)
    }
}

/// Reads the rows and columns of a [`ProbePlan`] out of a frame texture (LB2b-2): the rows are
/// copied into one staging texture and the columns into another (the columns of one extent as one
/// block, see `ProbePlan::layout`), one map each, and their bytes are packed as
/// `anim_trace::RawLines` expects. The strips must lie on the texture (the caller clamps them to
/// the monitor).
#[derive(Default)]
pub struct LineProbe {
    rows: Option<(ID3D11Texture2D, u32, u32)>,
    cols: Option<(ID3D11Texture2D, u32, u32)>,
}

impl LineProbe {
    /// The raw bytes of every strip of `plan` in this frame; `None` when a staging texture cannot
    /// be made or mapped. `out` is a buffer to reuse.
    pub fn read(
        &mut self,
        d3d: &D3d,
        texture: &ID3D11Texture2D,
        plan: &ProbePlan,
        mut out: Vec<u8>,
    ) -> Option<Vec<u8>> {
        let layout = plan.layout();
        out.clear();
        out.resize((layout.rows_px + layout.col_rows * layout.col_stride) * 4, 0);
        let copy = |staging: &ID3D11Texture2D, strip: &Strip, vertical: bool, dest: (u32, u32)| {
            let src_box = if vertical {
                D3D11_BOX { left: strip.at as u32, top: strip.from as u32, front: 0, right: strip.at as u32 + 1, bottom: strip.to as u32, back: 1 }
            } else {
                D3D11_BOX { left: strip.from as u32, top: strip.at as u32, front: 0, right: strip.to as u32, bottom: strip.at as u32 + 1, back: 1 }
            };
            unsafe { d3d.context.CopySubresourceRegion(staging, 0, dest.0, dest.1, 0, texture, 0, Some(&src_box)) };
        };
        if !plan.rows.is_empty() {
            let (w, h) = (plan.rows.iter().map(Strip::len).max().unwrap_or(1) as u32, plan.rows.len() as u32);
            if !matches!(&self.rows, Some((_, rw, rh)) if *rw == w && *rh == h) {
                self.rows = Some((bgra_staging(d3d, w, h)?, w, h));
            }
            let (staging, _, _) = self.rows.as_ref()?;
            for (i, strip) in plan.rows.iter().enumerate() {
                copy(staging, strip, false, (0, i as u32));
            }
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            unsafe { d3d.context.Map(staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped)) }.ok()?;
            let pitch = mapped.RowPitch as usize;
            // Safety: the mapped surface is `h` rows of `RowPitch` bytes, valid until Unmap.
            let src = unsafe { std::slice::from_raw_parts(mapped.pData as *const u8, pitch * h as usize) };
            for (i, strip) in plan.rows.iter().enumerate() {
                let bytes = strip.len() * 4;
                out[layout.row_offset[i] * 4..][..bytes].copy_from_slice(&src[i * pitch..][..bytes]);
            }
            unsafe { d3d.context.Unmap(staging, 0) };
        }
        if !plan.cols.is_empty() {
            let (w, h) = (layout.col_stride as u32, layout.col_rows as u32);
            if !matches!(&self.cols, Some((_, cw, ch)) if *cw == w && *ch == h) {
                self.cols = Some((bgra_staging(d3d, w, h)?, w, h));
            }
            let (staging, _, _) = self.cols.as_ref()?;
            for (j, strip) in plan.cols.iter().enumerate() {
                let (y0, x) = layout.col_slot[j];
                copy(staging, strip, true, (x as u32, y0 as u32));
            }
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            unsafe { d3d.context.Map(staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped)) }.ok()?;
            let (pitch, row_bytes, base) = (mapped.RowPitch as usize, w as usize * 4, layout.rows_px * 4);
            // Safety: as above.
            let src = unsafe { std::slice::from_raw_parts(mapped.pData as *const u8, pitch * h as usize) };
            for k in 0..h as usize {
                out[base + k * row_bytes..][..row_bytes].copy_from_slice(&src[k * pitch..][..row_bytes]);
            }
            unsafe { d3d.context.Unmap(staging, 0) };
        }
        Some(out)
    }
}

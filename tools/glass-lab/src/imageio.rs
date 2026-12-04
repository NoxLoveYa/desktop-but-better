//! PNG output and the CPU-side image work (crops, zoom, compare sheet, layer checks).

use std::path::Path;

use crate::gpu::Rect;

pub fn save_png(path: &Path, rgba: &[u8], w: u32, h: u32) -> Result<(), String> {
    image::save_buffer(path, rgba, w, h, image::ColorType::Rgba8)
        .map_err(|e| format!("{}: {e}", path.display()))
}

/// PNG stores straight alpha; the GPU layer is premultiplied.
pub fn unpremultiply(premultiplied: &[u8]) -> Vec<u8> {
    let mut out = premultiplied.to_vec();
    for px in out.as_chunks_mut::<4>().0 {
        let a = u32::from(px[3]);
        for c in &mut px[..3] {
            *c = (u32::from(*c) * 255 + a / 2)
                .checked_div(a)
                .map_or(0, |v| v.min(255) as u8);
        }
    }
    out
}

pub struct Image {
    pub rgba: Vec<u8>,
    pub w: u32,
    pub h: u32,
}

impl Image {
    pub fn new(w: u32, h: u32, fill: [u8; 4]) -> Self {
        Self {
            rgba: fill.repeat((w * h) as usize),
            w,
            h,
        }
    }

    pub fn crop(&self, r: Rect) -> Image {
        let mut out = Image::new(r.w, r.h, [0, 0, 0, 255]);
        for y in 0..r.h as i32 {
            for x in 0..r.w as i32 {
                let (sx, sy) = (r.x + x, r.y + y);
                if sx >= 0 && sy >= 0 && (sx as u32) < self.w && (sy as u32) < self.h {
                    let s = ((sy as u32 * self.w + sx as u32) * 4) as usize;
                    let d = ((y as u32 * r.w + x as u32) * 4) as usize;
                    out.rgba[d..d + 4].copy_from_slice(&self.rgba[s..s + 4]);
                }
            }
        }
        out
    }

    /// Nearest-neighbour integer zoom.
    pub fn zoom(&self, k: u32) -> Image {
        let mut out = Image::new(self.w * k, self.h * k, [0, 0, 0, 255]);
        for y in 0..out.h {
            for x in 0..out.w {
                let s = (((y / k) * self.w + x / k) * 4) as usize;
                let d = ((y * out.w + x) * 4) as usize;
                out.rgba[d..d + 4].copy_from_slice(&self.rgba[s..s + 4]);
            }
        }
        out
    }

    pub fn blit(&mut self, src: &Image, x: u32, y: u32) {
        for row in 0..src.h {
            let s = (row * src.w * 4) as usize;
            let d = (((y + row) * self.w + x) * 4) as usize;
            self.rgba[d..d + (src.w * 4) as usize]
                .copy_from_slice(&src.rgba[s..s + (src.w * 4) as usize]);
        }
    }
}

/// Sheet: row 1 = reference | final, around the glass; row 2 = 4x zoom of the top-left
/// edge; row 3 = 4x zoom of the bottom-right edge. Left column is always the reference.
pub fn compare_sheet(reference: &Image, fin: &Image, glass: Rect) -> Image {
    const CONTEXT: i32 = 80;
    const ZOOM: u32 = 4;
    const ZOOM_W: u32 = 140;
    const ZOOM_H: u32 = 80;
    const GAP: u32 = 8;

    let around = Rect {
        x: glass.x - CONTEXT,
        y: glass.y - CONTEXT,
        w: glass.w + 2 * CONTEXT as u32,
        h: glass.h + 2 * CONTEXT as u32,
    };
    let top_left = Rect {
        x: glass.x - 10,
        y: glass.y - 10,
        w: ZOOM_W,
        h: ZOOM_H,
    };
    let bottom_right = Rect {
        x: glass.x + glass.w as i32 - ZOOM_W as i32 + 10,
        y: glass.y + glass.h as i32 - ZOOM_H as i32 + 10,
        w: ZOOM_W,
        h: ZOOM_H,
    };

    let cell_w = around.w.max(ZOOM_W * ZOOM);
    let cell_h = around.h.max(ZOOM_H * ZOOM);
    let mut sheet = Image::new(
        cell_w * 2 + GAP * 3,
        cell_h * 3 + GAP * 4,
        [90, 90, 90, 255],
    );
    for (col, img) in [reference, fin].into_iter().enumerate() {
        let x = GAP + col as u32 * (cell_w + GAP);
        sheet.blit(&img.crop(around), x, GAP);
        sheet.blit(&img.crop(top_left).zoom(ZOOM), x, GAP * 2 + cell_h);
        sheet.blit(&img.crop(bottom_right).zoom(ZOOM), x, GAP * 3 + cell_h * 2);
    }
    sheet
}

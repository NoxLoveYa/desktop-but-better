//! An app's tray icon as pixels: `HICON` (a user handle valid in every process of the session) to straight-alpha RGBA.
//!
//! Called on the tray host's thread while the app is still blocked in its `Shell_NotifyIcon` call, so the handle is valid.
//! The pictures are cached by content: an app that sets the same icon every second costs one comparison, not one `Arc`.

use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::Arc;

use windows::Win32::Graphics::Gdi::{
    DeleteObject, GetDC, GetDIBits, GetObjectW, ReleaseDC, BITMAP, BITMAPINFO, BITMAPINFOHEADER,
    BI_RGB, DIB_RGB_COLORS, HBITMAP, HGDIOBJ,
};
use windows::Win32::UI::WindowsAndMessaging::{GetIconInfo, HICON, ICONINFO};

use super::model::{Image, MAX_IMAGE_SIDE};

/// Pictures kept by content at most (an icon each); when more, the ones no icon uses any more are dropped.
const CACHE_LIMIT: usize = 512;

/// The pixels of `hicon`, or why not. A colour icon with an alpha channel keeps it; one without gets its transparency from
/// the AND mask (a black mask pixel is opaque).
pub fn extract(hicon: isize) -> Result<Image, String> {
    let mut info = ICONINFO::default();
    // SAFETY: `info` outlives the call; an invalid handle makes the call fail.
    unsafe { GetIconInfo(HICON(hicon as *mut c_void), &mut info) }
        .map_err(|e| format!("GetIconInfo: {e}"))?;
    let (color, mask) = (info.hbmColor, info.hbmMask);
    let result = read_colour(color, mask);
    // SAFETY: the bitmaps came from `GetIconInfo` and belong to us now.
    unsafe {
        if !color.is_invalid() {
            let _ = DeleteObject(HGDIOBJ(color.0));
        }
        if !mask.is_invalid() {
            let _ = DeleteObject(HGDIOBJ(mask.0));
        }
    }
    result
}

fn read_colour(color: HBITMAP, mask: HBITMAP) -> Result<Image, String> {
    if color.is_invalid() {
        return Err("monochrome icon (no colour bitmap)".to_owned());
    }
    let mut bm = BITMAP::default();
    // SAFETY: `bm` outlives the call and the size is its own.
    let got = unsafe {
        GetObjectW(
            HGDIOBJ(color.0),
            size_of::<BITMAP>() as i32,
            Some((&mut bm as *mut BITMAP).cast()),
        )
    };
    if got == 0
        || bm.bmWidth <= 0
        || bm.bmHeight <= 0
        || bm.bmWidth as u32 > MAX_IMAGE_SIDE
        || bm.bmHeight as u32 > MAX_IMAGE_SIDE
    {
        return Err(format!("GetObject: {got}, {}x{}", bm.bmWidth, bm.bmHeight));
    }
    let (w, h) = (bm.bmWidth as u32, bm.bmHeight as u32);
    let mut px = read_bits(color, w, h)?;
    if px.as_chunks::<4>().0.iter().all(|p| p[3] == 0) && !mask.is_invalid() {
        if let Ok(m) = read_bits(mask, w, h) {
            for (p, mp) in px
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .zip(m.as_chunks::<4>().0)
            {
                p[3] = if mp[0] == 0 { 255 } else { 0 };
            }
        }
    }
    for p in px.as_chunks_mut::<4>().0 {
        p.swap(0, 2); // BGRA to RGBA
    }
    Ok(Image::new(w, h, px))
}

/// The bitmap's pixels as 32-bit rows from the top.
fn read_bits(bmp: HBITMAP, w: u32, h: u32) -> Result<Vec<u8>, String> {
    let mut hdr = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w as i32,
            biHeight: -(h as i32),
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut buf = vec![0u8; (w * h * 4) as usize];
    // SAFETY: the screen DC is released below; `buf` holds w * h 32-bit pixels, as the header says.
    let lines = unsafe {
        let dc = GetDC(None);
        let n = GetDIBits(
            dc,
            bmp,
            0,
            h,
            Some(buf.as_mut_ptr().cast()),
            &mut hdr,
            DIB_RGB_COLORS,
        );
        ReleaseDC(None, dc);
        n
    };
    if lines == 0 {
        return Err("GetDIBits failed".to_owned());
    }
    Ok(buf)
}

/// Pictures by content: asking for one that exists gives the same `Arc`.
#[derive(Default)]
pub struct Cache {
    by_hash: HashMap<u64, Arc<Image>>,
}

impl Cache {
    pub fn intern(&mut self, img: Image) -> Arc<Image> {
        if let Some(have) = self.by_hash.get(&img.hash) {
            // The hash is 64 bits of FNV: the pixels decide.
            if **have == img {
                return have.clone();
            }
        }
        if self.by_hash.len() >= CACHE_LIMIT {
            self.by_hash.retain(|_, v| Arc::strong_count(v) > 1);
        }
        let arc = Arc::new(img);
        // A full cache of pictures that are all in use keeps growing by this one: bounded by the icon table.
        self.by_hash.insert(arc.hash, arc.clone());
        arc
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.by_hash.len()
    }
}

#[cfg(test)]
mod tests;

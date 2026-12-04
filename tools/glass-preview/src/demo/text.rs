//! CPU text for the demo's label: GDI draws white, grayscale-antialiased glyphs into a DIB
//! section, and the coverage becomes the alpha of a straight-alpha RGBA image.
//!
//! GDI rather than DirectWrite: the label is one line of solid-colour text (the colour comes
//! from the scheme, as the quad's fill, so the image is white and never redrawn for a scheme
//! change), which needs coverage and nothing else. GDI does that with the `Win32_Graphics_Gdi`
//! feature the crate already has; DirectWrite would add COM, a bitmap render target and
//! several `windows` features for the same grayscale mask. ClearType is not used on purpose:
//! its coloured fringes belong to one background colour.

use windows::{
    core::w,
    Win32::{
        Foundation::{COLORREF, SIZE},
        Graphics::Gdi::{
            CreateCompatibleDC, CreateDIBSection, CreateFontW, DeleteDC, DeleteObject, GdiFlush,
            GetTextExtentPoint32W, SelectObject, SetBkMode, SetTextColor, TextOutW,
            ANTIALIASED_QUALITY, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, CLIP_DEFAULT_PRECIS,
            DEFAULT_CHARSET, DEFAULT_PITCH, DIB_RGB_COLORS, FF_DONTCARE, FW_SEMIBOLD, HBITMAP, HDC,
            HFONT, HGDIOBJ, OUT_DEFAULT_PRECIS, TRANSPARENT,
        },
    },
};

/// Transparent pixels around the glyphs, so antialiased edges and overhangs are not clipped.
const PAD: i32 = 2;

/// Straight-alpha RGBA8, white with the glyph coverage as alpha.
pub struct TextImage {
    pub rgba: Vec<u8>,
    pub size: [u32; 2],
}

/// The GDI objects of one rasterisation, released in `Drop` whatever happens.
struct Canvas {
    dc: HDC,
    font: HFONT,
    bitmap: HBITMAP,
    previous: [HGDIOBJ; 2],
}

impl Drop for Canvas {
    fn drop(&mut self) {
        // SAFETY: the handles were created by `rasterize` and are released once, after
        // selecting the original objects back into the DC.
        unsafe {
            SelectObject(self.dc, self.previous[0]);
            SelectObject(self.dc, self.previous[1]);
            let _ = DeleteObject(self.bitmap.into());
            let _ = DeleteObject(self.font.into());
            let _ = DeleteDC(self.dc);
        }
    }
}

/// Creates the label font: Segoe UI semibold at `px` pixels of em height. When GDI refuses it
/// the failure is logged and the system's default face is used instead at the same height, so
/// the label still follows the layout; when that fails too it is logged and there is no label.
///
/// SAFETY: plain GDI calls; the returned font must be deleted by the caller.
unsafe fn create_font(px: u32) -> Option<HFONT> {
    let faces = [
        (w!("Segoe UI"), "Segoe UI"),
        (w!(""), "the system's default face"),
    ];
    for (i, (face, name)) in faces.into_iter().enumerate() {
        let font = CreateFontW(
            -(px.min(512) as i32),
            0,
            0,
            0,
            FW_SEMIBOLD.0 as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            ANTIALIASED_QUALITY,
            u32::from(DEFAULT_PITCH.0) | u32::from(FF_DONTCARE.0),
            face,
        );
        if !font.is_invalid() {
            if i > 0 {
                outln!("demo label: Segoe UI is not available, drawing it in {name}");
            }
            return Some(font);
        }
        errln!("demo label: CreateFontW({name}) failed");
    }
    errln!("demo label: no font could be created, the demo has no label");
    None
}

/// Rasterises one line of `text` in Segoe UI semibold at `px` pixels of em height. `None` for
/// an empty line or when GDI refuses (the demo then has no label).
pub fn rasterize(text: &str, px: u32) -> Option<TextImage> {
    let wide: Vec<u16> = text.encode_utf16().collect();
    if wide.is_empty() || px == 0 {
        return None;
    }
    // SAFETY: plain GDI calls on handles made here; the DIB's bits are read while the bitmap
    // is alive and after `GdiFlush`, within the `w * h * 4` bytes it was created with.
    unsafe {
        let dc = CreateCompatibleDC(None);
        if dc.is_invalid() {
            return None;
        }
        let Some(font) = create_font(px) else {
            let _ = DeleteDC(dc);
            return None;
        };
        let previous_font = SelectObject(dc, font.into());
        let mut extent = SIZE::default();
        if !GetTextExtentPoint32W(dc, &wide, &mut extent).as_bool() || extent.cx <= 0 {
            SelectObject(dc, previous_font);
            let _ = DeleteObject(font.into());
            let _ = DeleteDC(dc);
            return None;
        }
        let (w, h) = (extent.cx + 2 * PAD, extent.cy + 2 * PAD);
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h, // top-down
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        let bitmap = match CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0) {
            Ok(bitmap) if !bits.is_null() => bitmap,
            _ => {
                SelectObject(dc, previous_font);
                let _ = DeleteObject(font.into());
                let _ = DeleteDC(dc);
                return None;
            }
        };
        let previous_bitmap = SelectObject(dc, bitmap.into());
        let canvas = Canvas {
            dc,
            font,
            bitmap,
            previous: [previous_font, previous_bitmap],
        };
        // A new DIB section is zeroed: black. White text on it leaves the coverage in every
        // colour channel.
        SetBkMode(canvas.dc, TRANSPARENT);
        SetTextColor(canvas.dc, COLORREF(0x00FF_FFFF));
        let _ = TextOutW(canvas.dc, PAD, PAD, &wide);
        let _ = GdiFlush();
        let bgra = std::slice::from_raw_parts(bits as *const u8, (w * h * 4) as usize);
        let rgba = bgra
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|p| [255, 255, 255, p[1]])
            .collect();
        Some(TextImage {
            rgba,
            size: [w as u32, h as u32],
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_becomes_white_with_coverage_alpha() {
        let img = rasterize("Layers demo", 16).expect("GDI can draw text");
        let [w, h] = img.size;
        assert_eq!(img.rgba.len(), (w * h * 4) as usize);
        assert!(w > 40 && h >= 16, "{w}x{h}");
        let alpha: Vec<u8> = img.rgba.chunks(4).map(|p| p[3]).collect();
        assert!(alpha.iter().any(|&a| a > 200), "no solid glyph pixel");
        assert!(
            alpha.iter().any(|&a| a > 0 && a < 255),
            "no antialiased edge"
        );
        assert!(img.rgba.chunks(4).all(|p| p[..3] == [255, 255, 255]));
        // The padding is empty.
        assert_eq!(alpha[0], 0);
    }

    #[test]
    fn bigger_text_is_bigger_and_nothing_gives_nothing() {
        let small = rasterize("Layers demo", 12).unwrap();
        let big = rasterize("Layers demo", 24).unwrap();
        assert!(big.size[0] > small.size[0] && big.size[1] > small.size[1]);
        assert!(rasterize("", 16).is_none());
        assert!(rasterize("x", 0).is_none());
    }
}

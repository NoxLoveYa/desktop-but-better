//! CPU text: GDI draws white, grayscale-antialiased glyphs into a DIB section, and the coverage
//! becomes the alpha of a straight-alpha RGBA image. A label is one such image used as a
//! quad's image, with the quad's fill as the text colour, so the image is white and is never
//! redrawn for a colour change.
//!
//! GDI rather than DirectWrite: one line of solid-colour text needs coverage and nothing else.
//! GDI does that with the `Win32_Graphics_Gdi` feature the workspace already has; DirectWrite
//! would add COM, a bitmap render target and several `windows` features for the same grayscale
//! mask. ClearType is not used on purpose: its coloured fringes belong to one background
//! colour.

use std::fmt;

use windows::{
    core::w,
    Win32::{
        Foundation::{COLORREF, SIZE},
        Graphics::Gdi::{
            CreateCompatibleDC, CreateDIBSection, CreateFontW, DeleteDC, DeleteObject, GdiFlush,
            GetTextExtentPoint32W, SelectObject, SetBkMode, SetTextColor, TextOutW,
            ANTIALIASED_QUALITY, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, CLIP_DEFAULT_PRECIS,
            DEFAULT_CHARSET, DEFAULT_PITCH, DIB_RGB_COLORS, FF_DONTCARE, FW_SEMIBOLD, HDC, HFONT,
            HGDIOBJ, OUT_DEFAULT_PRECIS, TRANSPARENT,
        },
    },
};

/// Transparent pixels around the glyphs, so antialiased edges and overhangs are not clipped.
const PAD: i32 = 2;

/// The face a label was drawn in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Face {
    /// Segoe UI semibold, the face asked for.
    SegoeUi,
    /// The system's default face at the same height, because GDI refused Segoe UI.
    SystemDefault,
}

/// Straight-alpha RGBA8, white with the glyph coverage as alpha.
pub struct TextImage {
    /// `size[0] * size[1]` pixels, row by row from the top.
    pub rgba: Vec<u8>,
    /// Width and height in pixels, padding included.
    pub size: [u32; 2],
    /// The face that was used. `SystemDefault` means the label does not look as designed.
    pub face: Face,
}

/// Why no image was made.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum TextError {
    /// The line is empty or the height is zero.
    Empty,
    /// GDI could not create Segoe UI nor the system's default face.
    NoFont,
    /// GDI refused another step (device context, text size, bitmap).
    Gdi,
}

impl fmt::Display for TextError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Empty => "no text to draw",
            Self::NoFont => "no font could be created",
            Self::Gdi => "GDI refused to draw the text",
        })
    }
}

impl std::error::Error for TextError {}

/// A device context, deleted on drop.
struct Dc(HDC);

impl Drop for Dc {
    fn drop(&mut self) {
        // SAFETY: the DC was created by `rasterize` and is deleted once, after the objects
        // selected into it were selected out (`Selection` drops first).
        let _ = unsafe { DeleteDC(self.0) };
    }
}

/// A GDI object (font or bitmap), deleted on drop.
struct Owned(HGDIOBJ);

impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: the object was created by `rasterize`, is not selected into a DC any more
        // (`Selection` drops first) and is deleted once.
        let _ = unsafe { DeleteObject(self.0) };
    }
}

/// An object selected into a DC; selects the previous one back on drop.
struct Selection {
    dc: HDC,
    previous: HGDIOBJ,
}

impl Selection {
    fn select(dc: HDC, object: HGDIOBJ) -> Self {
        // SAFETY: `dc` and `object` are valid handles that outlive the selection (the guards
        // are declared in an order that drops this one first).
        let previous = unsafe { SelectObject(dc, object) };
        Self { dc, previous }
    }
}

impl Drop for Selection {
    fn drop(&mut self) {
        // SAFETY: puts back the object `select` replaced, in the DC it was selected into.
        unsafe { SelectObject(self.dc, self.previous) };
    }
}

/// Creates the label font: Segoe UI semibold at `px` pixels of em height, else the system's
/// default face at the same height, so a label still follows the layout.
fn create_font(px: u32) -> Option<(Owned, Face)> {
    let faces = [
        (w!("Segoe UI"), Face::SegoeUi),
        (w!(""), Face::SystemDefault),
    ];
    for (face, which) in faces {
        // SAFETY: a plain GDI call; `face` is a NUL-terminated string that lives through it.
        let font: HFONT = unsafe {
            CreateFontW(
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
            )
        };
        if !font.is_invalid() {
            return Some((Owned(font.into()), which));
        }
    }
    None
}

/// Rasterises one line of `text` in Segoe UI semibold at `px` pixels of em height.
/// [`TextError::Empty`] for an empty line or a zero height; the other errors mean GDI refused,
/// and the caller shows no label.
pub fn rasterize(text: &str, px: u32) -> Result<TextImage, TextError> {
    let wide: Vec<u16> = text.encode_utf16().collect();
    if wide.is_empty() || px == 0 {
        return Err(TextError::Empty);
    }
    // SAFETY: a plain GDI call; a null handle is checked just below.
    let dc = unsafe { CreateCompatibleDC(None) };
    if dc.is_invalid() {
        return Err(TextError::Gdi);
    }
    // The guards drop in reverse order: selections, then the bitmap and the font, then the DC.
    let dc = Dc(dc);
    let (font, face) = create_font(px).ok_or(TextError::NoFont)?;
    let _font_selected = Selection::select(dc.0, font.0);

    let mut extent = SIZE::default();
    // SAFETY: `wide` and `extent` are live; the call reads the string and writes the extent.
    if !unsafe { GetTextExtentPoint32W(dc.0, &wide, &mut extent) }.as_bool() || extent.cx <= 0 {
        return Err(TextError::Gdi);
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
    // SAFETY: `info` and `bits` are live; GDI allocates the pixel memory and keeps it alive
    // as long as the bitmap does.
    let bitmap =
        match unsafe { CreateDIBSection(Some(dc.0), &info, DIB_RGB_COLORS, &mut bits, None, 0) } {
            Ok(bitmap) if !bits.is_null() => Owned(bitmap.into()),
            _ => return Err(TextError::Gdi),
        };
    let _bitmap_selected = Selection::select(dc.0, bitmap.0);

    // A new DIB section is zeroed: black. White text on it leaves the coverage in every
    // colour channel.
    // SAFETY: plain GDI calls on the DC made above; `wide` outlives `TextOutW`.
    unsafe {
        SetBkMode(dc.0, TRANSPARENT);
        SetTextColor(dc.0, COLORREF(0x00FF_FFFF));
        let _ = TextOutW(dc.0, PAD, PAD, &wide);
        let _ = GdiFlush();
    }
    // SAFETY: after `GdiFlush` the DIB holds `w * h * 4` bytes at `bits`, valid while the
    // bitmap is alive (it is, until this function returns).
    let bgra = unsafe { std::slice::from_raw_parts(bits as *const u8, (w * h * 4) as usize) };
    let rgba = bgra
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|p| [255, 255, 255, p[1]])
        .collect();
    Ok(TextImage {
        rgba,
        size: [w as u32, h as u32],
        face,
    })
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
        assert_eq!(rasterize("", 16).err(), Some(TextError::Empty));
        assert_eq!(rasterize("x", 0).err(), Some(TextError::Empty));
    }
}

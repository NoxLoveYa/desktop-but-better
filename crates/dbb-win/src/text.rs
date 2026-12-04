//! CPU text: GDI draws white, grayscale-antialiased glyphs into a DIB section, and the coverage
//! becomes the alpha of a straight-alpha RGBA image. A label is one such image used as a
//! quad's image, with the quad's fill as the text colour, so the image is white and is never
//! redrawn for a colour change.
//!
//! A [`TextStyle`] says how: pixel height, [`Weight`], an optional width limit (the line ends
//! in an ellipsis when it does not fit) and an optional [`Shadow`]. The shadow is a second,
//! blurred coverage image ([`ShadowImage`]) that the caller draws first, tinted dark.
//! [`measure`] gives the size [`rasterize`] would produce, for layout.
//!
//! GDI rather than DirectWrite: one line of solid-colour text needs coverage and nothing else.
//! GDI does that with the `Win32_Graphics_Gdi` feature the workspace already has; DirectWrite
//! would add COM, a bitmap render target and several `windows` features for the same grayscale
//! mask. ClearType is not used on purpose: its coloured fringes belong to one background
//! colour.

use std::fmt;

use windows::{
    Win32::{
        Foundation::{COLORREF, SIZE},
        Graphics::Gdi::{
            ANTIALIASED_QUALITY, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CLIP_DEFAULT_PRECIS,
            CreateCompatibleDC, CreateDIBSection, CreateFontW, DEFAULT_CHARSET, DEFAULT_PITCH,
            DIB_RGB_COLORS, DeleteDC, DeleteObject, FF_DONTCARE, FW_REGULAR, FW_SEMIBOLD, GdiFlush,
            GetTextExtentExPointW, GetTextExtentPoint32W, HDC, HFONT, HGDIOBJ, OUT_DEFAULT_PRECIS,
            SelectObject, SetBkMode, SetTextColor, TRANSPARENT, TextOutW,
        },
    },
    core::{PCWSTR, w},
};

/// Transparent pixels around the glyphs, so antialiased edges and overhangs are not clipped.
const PAD: i32 = 2;

/// The horizontal ellipsis character, U+2026.
const ELLIPSIS: u16 = 0x2026;

/// The largest em height GDI is asked for.
const MAX_PX: u32 = 512;

/// The largest shadow blur radius, in pixels.
const MAX_BLUR: u32 = 64;

/// The face a label was drawn in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Face {
    /// Segoe UI, the face asked for.
    SegoeUi,
    /// The system's default face at the same height, because GDI refused Segoe UI.
    SystemDefault,
}

/// The weight of a label's font.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Weight {
    /// Regular (400): window titles, secondary text.
    Regular,
    /// Semibold (600): app names, dock labels.
    Semibold,
}

impl Weight {
    fn gdi(self) -> i32 {
        match self {
            Self::Regular => FW_REGULAR.0 as i32,
            Self::Semibold => FW_SEMIBOLD.0 as i32,
        }
    }
}

/// A text shadow: the label's coverage, shifted and blurred.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shadow {
    /// Shift of the shadow against the text, in pixels (x right, y down).
    pub offset: [i32; 2],
    /// Blur radius in pixels, like a CSS `text-shadow` blur (the Gaussian's sigma is half of
    /// it). Zero is a hard copy. At most 64.
    pub blur: u32,
}

/// How a line of text is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextStyle {
    /// Em height in pixels.
    pub px: u32,
    /// Font weight.
    pub weight: Weight,
    /// Upper bound for the width of the image, padding included. A longer line is cut and ends
    /// in an ellipsis. `None` draws the whole line.
    pub max_width: Option<u32>,
    /// Draws a second, blurred coverage image for a shadow.
    pub shadow: Option<Shadow>,
}

impl TextStyle {
    /// Semibold, no width limit, no shadow.
    pub const fn semibold(px: u32) -> Self {
        Self::new(px, Weight::Semibold)
    }

    /// Regular, no width limit, no shadow.
    pub const fn regular(px: u32) -> Self {
        Self::new(px, Weight::Regular)
    }

    /// A style with no width limit and no shadow.
    pub const fn new(px: u32, weight: Weight) -> Self {
        Self {
            px,
            weight,
            max_width: None,
            shadow: None,
        }
    }

    /// The same style with a width limit.
    pub const fn with_max_width(mut self, max_width: u32) -> Self {
        self.max_width = Some(max_width);
        self
    }

    /// The same style with a shadow.
    pub const fn with_shadow(mut self, shadow: Shadow) -> Self {
        self.shadow = Some(shadow);
        self
    }
}

/// A bare height is a semibold label with no limit and no shadow, the style of the first
/// labels.
impl From<u32> for TextStyle {
    fn from(px: u32) -> Self {
        Self::semibold(px)
    }
}

/// Straight-alpha RGBA8, white with the glyph coverage as alpha.
pub struct TextImage {
    /// `size[0] * size[1]` pixels, row by row from the top.
    pub rgba: Vec<u8>,
    /// Width and height in pixels, padding included.
    pub size: [u32; 2],
    /// The face that was used. `SystemDefault` means the label does not look as designed.
    pub face: Face,
    /// The line did not fit `max_width` and ends in an ellipsis.
    pub truncated: bool,
    /// The blurred shadow, when the style asked for one.
    pub shadow: Option<ShadowImage>,
}

/// The shadow of a label: white coverage like [`TextImage`], blurred, and bigger than the text
/// image by the blur's reach on every side.
pub struct ShadowImage {
    /// `size[0] * size[1]` pixels, row by row from the top.
    pub rgba: Vec<u8>,
    /// Width and height in pixels.
    pub size: [u32; 2],
    /// Where the top-left pixel of this image lies against the top-left pixel of the text
    /// image, in pixels. Usually negative on both axes.
    pub origin: [i32; 2],
}

/// The size a line takes, from [`measure`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextMetrics {
    /// Width and height of the text image, padding included, shadow not. The same as the
    /// `size` of the [`TextImage`] that [`rasterize`] makes.
    pub size: [u32; 2],
    /// The line is cut and ends in an ellipsis.
    pub truncated: bool,
}

/// Why no image was made.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum TextError {
    /// The line is empty, the height is zero, or `max_width` is too small for even an
    /// ellipsis.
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
        // SAFETY: the DC was created by `Context::new` and is deleted once, after the objects
        // selected into it were selected out (`Selection` drops first).
        let _ = unsafe { DeleteDC(self.0) };
    }
}

/// A GDI object (font or bitmap), deleted on drop.
struct Owned(HGDIOBJ);

impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: the object was created by this module, is not selected into a DC any more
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

/// Creates the label font: Segoe UI at `px` pixels of em height, else the system's default
/// face at the same height, so a label still follows the layout.
fn create_font(px: u32, weight: Weight) -> Option<(Owned, Face)> {
    let faces = [
        (w!("Segoe UI"), Face::SegoeUi),
        (w!(""), Face::SystemDefault),
    ];
    for (face, which) in faces {
        // SAFETY: a plain GDI call; `face` is a NUL-terminated string that lives through it.
        let font: HFONT = unsafe {
            CreateFontW(
                -(px.min(MAX_PX) as i32),
                0,
                0,
                0,
                weight.gdi(),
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

/// A memory DC with the label font selected: measures text and draws it.
struct Context {
    // Field order is drop order: the selection first, then the font, then the DC.
    _font_selected: Selection,
    _font: Owned,
    dc: Dc,
    face: Face,
}

impl Context {
    fn new(style: &TextStyle) -> Result<Self, TextError> {
        if style.px == 0 {
            return Err(TextError::Empty);
        }
        // SAFETY: a plain GDI call; a null handle is checked just below.
        let dc = unsafe { CreateCompatibleDC(None) };
        if dc.is_invalid() {
            return Err(TextError::Gdi);
        }
        let dc = Dc(dc);
        let (font, face) = create_font(style.px, style.weight).ok_or(TextError::NoFont)?;
        Ok(Self {
            _font_selected: Selection::select(dc.0, font.0),
            _font: font,
            dc,
            face,
        })
    }

    /// The advance width and the height of `wide` in the selected font.
    fn extent(&self, wide: &[u16]) -> Result<SIZE, TextError> {
        let mut extent = SIZE::default();
        // SAFETY: `wide` and `extent` are live; the call reads the string and writes the extent.
        if unsafe { GetTextExtentPoint32W(self.dc.0, wide, &mut extent) }.as_bool() && extent.cx > 0
        {
            Ok(extent)
        } else {
            Err(TextError::Gdi)
        }
    }

    /// How many UTF-16 units of `wide` fit in `room` pixels.
    fn fit(&self, wide: &[u16], room: i32) -> Result<usize, TextError> {
        let mut fit = 0i32;
        let mut extent = SIZE::default();
        let len = i32::try_from(wide.len()).map_err(|_| TextError::Gdi)?;
        // SAFETY: `wide` (`len` units, no terminator needed because the count is given), `fit`
        // and `extent` are live; the call reads the string and writes the count that fits and
        // the extent of those units.
        let ok = unsafe {
            GetTextExtentExPointW(
                self.dc.0,
                PCWSTR(wide.as_ptr()),
                len,
                room,
                Some(&mut fit),
                None,
                &mut extent,
            )
        };
        if ok.as_bool() {
            Ok(usize::try_from(fit).unwrap_or(0).min(wide.len()))
        } else {
            Err(TextError::Gdi)
        }
    }
}

/// The units to draw and their size.
struct Layout {
    wide: Vec<u16>,
    /// Advance width and height of `wide`.
    extent: SIZE,
    truncated: bool,
}

impl Layout {
    /// Width and height of the image, padding included.
    fn image_size(&self) -> [i32; 2] {
        [self.extent.cx + 2 * PAD, self.extent.cy + 2 * PAD]
    }
}

/// Lays `text` out in one line, cutting it and ending it in an ellipsis when the image would
/// be wider than `max_width`.
fn layout(ctx: &Context, text: &str, max_width: Option<u32>) -> Result<Layout, TextError> {
    let wide: Vec<u16> = text.encode_utf16().collect();
    if wide.is_empty() {
        return Err(TextError::Empty);
    }
    let extent = ctx.extent(&wide)?;
    let Some(max_width) = max_width else {
        return Ok(Layout {
            wide,
            extent,
            truncated: false,
        });
    };
    let budget = i32::try_from(max_width).unwrap_or(i32::MAX) - 2 * PAD;
    if extent.cx <= budget {
        return Ok(Layout {
            wide,
            extent,
            truncated: false,
        });
    }

    let ellipsis_extent = ctx.extent(&[ELLIPSIS])?;
    if ellipsis_extent.cx > budget {
        return Err(TextError::Empty);
    }
    let mut keep = ctx.fit(&wide, budget - ellipsis_extent.cx)?;
    // Kerning can make the cut text plus the ellipsis a pixel wider than the sum of the parts;
    // give units back until the whole line is inside the budget.
    loop {
        keep = trim_cut(&wide, keep);
        let mut cut: Vec<u16> = wide[..keep].to_vec();
        cut.push(ELLIPSIS);
        let extent = ctx.extent(&cut)?;
        if extent.cx <= budget || keep == 0 {
            return Ok(Layout {
                wide: cut,
                extent,
                truncated: true,
            });
        }
        keep -= 1;
    }
}

/// `keep` moved down so that the cut is not inside a surrogate pair and the kept text does not
/// end in blanks (a gap before the ellipsis).
fn trim_cut(wide: &[u16], mut keep: usize) -> usize {
    while keep > 0 {
        let last = wide[keep - 1];
        let blank = char::from_u32(u32::from(last)).is_some_and(char::is_whitespace);
        let high_surrogate = (0xD800..0xDC00).contains(&last);
        if blank || high_surrogate {
            keep -= 1;
        } else {
            break;
        }
    }
    keep
}

/// The size [`rasterize`] would give `text` in `style`, without drawing it, for layout. The
/// shadow is not part of it.
pub fn measure(text: &str, style: impl Into<TextStyle>) -> Result<TextMetrics, TextError> {
    let style = style.into();
    let ctx = Context::new(&style)?;
    let layout = layout(&ctx, text, style.max_width)?;
    let [w, h] = layout.image_size();
    Ok(TextMetrics {
        size: [w as u32, h as u32],
        truncated: layout.truncated,
    })
}

/// Rasterises one line of `text` in Segoe UI. A bare `u32` is a semibold line of that em
/// height in pixels; a [`TextStyle`] adds the weight, a width limit and a shadow.
/// [`TextError::Empty`] for an empty line, a zero height or a limit narrower than an
/// ellipsis; the other errors mean GDI refused, and the caller shows no label.
pub fn rasterize(text: &str, style: impl Into<TextStyle>) -> Result<TextImage, TextError> {
    let style = style.into();
    let ctx = Context::new(&style)?;
    let layout = layout(&ctx, text, style.max_width)?;
    let [w, h] = layout.image_size();
    let dc = ctx.dc.0;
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
        match unsafe { CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0) } {
            Ok(bitmap) if !bits.is_null() => Owned(bitmap.into()),
            _ => return Err(TextError::Gdi),
        };
    let _bitmap_selected = Selection::select(dc, bitmap.0);

    // A new DIB section is zeroed: black. White text on it leaves the coverage in every
    // colour channel.
    // SAFETY: plain GDI calls on the DC made above; `layout.wide` outlives `TextOutW`.
    unsafe {
        SetBkMode(dc, TRANSPARENT);
        SetTextColor(dc, COLORREF(0x00FF_FFFF));
        let _ = TextOutW(dc, PAD, PAD, &layout.wide);
        let _ = GdiFlush();
    }
    // SAFETY: after `GdiFlush` the DIB holds `w * h * 4` bytes at `bits`, valid while the
    // bitmap is alive (it is, until this function returns).
    let bgra = unsafe { std::slice::from_raw_parts(bits as *const u8, (w * h * 4) as usize) };
    let alpha: Vec<u8> = bgra.as_chunks::<4>().0.iter().map(|p| p[1]).collect();
    let size = [w as u32, h as u32];
    let shadow = style.shadow.map(|s| shadow_image(&alpha, size, s));
    Ok(TextImage {
        rgba: white_with_alpha(&alpha),
        size,
        face: ctx.face,
        truncated: layout.truncated,
        shadow,
    })
}

/// White RGBA with `alpha` as the alpha channel.
fn white_with_alpha(alpha: &[u8]) -> Vec<u8> {
    alpha.iter().flat_map(|&a| [255, 255, 255, a]).collect()
}

/// The shadow of the coverage `alpha` (`size` pixels): copied into a bigger image, blurred.
fn shadow_image(alpha: &[u8], size: [u32; 2], shadow: Shadow) -> ShadowImage {
    let blur = shadow.blur.min(MAX_BLUR);
    let sigma = blur as f32 / 2.0;
    let reach = (sigma * 3.0).ceil() as usize;
    let [w, h] = size.map(|v| v as usize);
    let (sw, sh) = (w + 2 * reach, h + 2 * reach);
    let mut grown = vec![0.0f32; sw * sh];
    for y in 0..h {
        for x in 0..w {
            grown[(y + reach) * sw + x + reach] = f32::from(alpha[y * w + x]) / 255.0;
        }
    }
    if reach > 0 {
        let kernel = gaussian_kernel(sigma, reach);
        grown = blur_axis(&grown, sw, sh, &kernel, true);
        grown = blur_axis(&grown, sw, sh, &kernel, false);
    }
    let alpha: Vec<u8> = grown
        .iter()
        .map(|v| (v * 255.0 + 0.5).clamp(0.0, 255.0) as u8)
        .collect();
    ShadowImage {
        rgba: white_with_alpha(&alpha),
        size: [sw as u32, sh as u32],
        origin: [
            shadow.offset[0] - reach as i32,
            shadow.offset[1] - reach as i32,
        ],
    }
}

/// A normalised Gaussian of `2 * reach + 1` taps.
fn gaussian_kernel(sigma: f32, reach: usize) -> Vec<f32> {
    let mut kernel: Vec<f32> = (0..=2 * reach)
        .map(|i| {
            let d = i as f32 - reach as f32;
            (-d * d / (2.0 * sigma * sigma)).exp()
        })
        .collect();
    let sum: f32 = kernel.iter().sum();
    kernel.iter_mut().for_each(|k| *k /= sum);
    kernel
}

/// One pass of a separable blur, along x or along y; outside the image counts as zero.
fn blur_axis(src: &[f32], w: usize, h: usize, kernel: &[f32], horizontal: bool) -> Vec<f32> {
    let reach = kernel.len() / 2;
    let mut out = vec![0.0f32; src.len()];
    for y in 0..h {
        for x in 0..w {
            let (pos, len) = if horizontal { (x, w) } else { (y, h) };
            let mut sum = 0.0;
            for (i, k) in kernel.iter().enumerate() {
                let Some(p) = (pos + i).checked_sub(reach).filter(|&p| p < len) else {
                    continue;
                };
                sum += k * if horizontal {
                    src[y * w + p]
                } else {
                    src[p * w + x]
                };
            }
            out[y * w + x] = sum;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "A fairly long window title that cannot fit";

    fn alpha_of(img: &TextImage) -> Vec<u8> {
        img.rgba.chunks(4).map(|p| p[3]).collect()
    }

    /// The index range of the columns that have ink.
    fn ink_columns(img: &TextImage) -> Option<(u32, u32)> {
        let [w, h] = img.size;
        let alpha = alpha_of(img);
        let has = |x: u32| (0..h).any(|y| alpha[(y * w + x) as usize] > 0);
        let first = (0..w).find(|&x| has(x))?;
        let last = (0..w).rev().find(|&x| has(x))?;
        Some((first, last))
    }

    #[test]
    fn text_becomes_white_with_coverage_alpha() {
        let img = rasterize("Layers demo", 16).expect("GDI can draw text");
        let [w, h] = img.size;
        assert_eq!(img.rgba.len(), (w * h * 4) as usize);
        assert!(w > 40 && h >= 16, "{w}x{h}");
        let alpha = alpha_of(&img);
        assert!(alpha.iter().any(|&a| a > 200), "no solid glyph pixel");
        assert!(
            alpha.iter().any(|&a| a > 0 && a < 255),
            "no antialiased edge"
        );
        assert!(img.rgba.chunks(4).all(|p| p[..3] == [255, 255, 255]));
        // The padding is empty.
        assert_eq!(alpha[0], 0);
        assert!(!img.truncated && img.shadow.is_none());
    }

    #[test]
    fn bigger_text_is_bigger_and_nothing_gives_nothing() {
        let small = rasterize("Layers demo", 12).unwrap();
        let big = rasterize("Layers demo", 24).unwrap();
        assert!(big.size[0] > small.size[0] && big.size[1] > small.size[1]);
        assert_eq!(rasterize("", 16).err(), Some(TextError::Empty));
        assert_eq!(rasterize("x", 0).err(), Some(TextError::Empty));
        assert_eq!(measure("", 16).err(), Some(TextError::Empty));
    }

    #[test]
    fn semibold_is_wider_than_regular() {
        let regular = measure("Window title", TextStyle::regular(14)).unwrap();
        let semibold = measure("Window title", TextStyle::semibold(14)).unwrap();
        assert!(
            semibold.size[0] > regular.size[0],
            "{regular:?} {semibold:?}"
        );
    }

    #[test]
    fn ellipsis_fits_the_width() {
        let natural = measure(SAMPLE, TextStyle::regular(13)).unwrap();
        assert!(!natural.truncated);
        for max in [natural.size[0] - 1, 200, 120, 60, 30] {
            let style = TextStyle::regular(13).with_max_width(max);
            let img = rasterize(SAMPLE, style).unwrap();
            assert!(img.truncated, "max {max}");
            assert!(img.size[0] <= max, "max {max}: image is {}", img.size[0]);
            assert_eq!(measure(SAMPLE, style).unwrap().size, img.size);
            let (_, last) = ink_columns(&img).expect("an ellipsis has ink");
            assert!(last < img.size[0]);
        }
        // A line that fits is untouched and keeps its natural size.
        let roomy = TextStyle::regular(13).with_max_width(natural.size[0]);
        let img = rasterize(SAMPLE, roomy).unwrap();
        assert!(!img.truncated);
        assert_eq!(img.size, natural.size);
    }

    #[test]
    fn the_cut_line_is_narrower_the_smaller_the_limit() {
        let wide = measure(SAMPLE, TextStyle::regular(13).with_max_width(180)).unwrap();
        let narrow = measure(SAMPLE, TextStyle::regular(13).with_max_width(90)).unwrap();
        assert!(narrow.size[0] < wide.size[0]);
    }

    #[test]
    fn a_limit_narrower_than_an_ellipsis_draws_nothing() {
        let style = TextStyle::regular(13).with_max_width(4);
        assert_eq!(rasterize(SAMPLE, style).err(), Some(TextError::Empty));
    }

    #[test]
    fn a_surrogate_pair_is_not_split() {
        let wide: Vec<u16> = "ab\u{1F600}cd".encode_utf16().collect();
        // Cutting after the high surrogate would split the pair.
        assert_eq!(trim_cut(&wide, 3), 2);
        assert_eq!(trim_cut(&wide, 4), 4);
        let spaced: Vec<u16> = "ab  cd".encode_utf16().collect();
        assert_eq!(trim_cut(&spaced, 4), 2);
    }

    #[test]
    fn the_shadow_pads_the_image_and_is_blurred() {
        let style = TextStyle::semibold(14).with_shadow(Shadow {
            offset: [0, 1],
            blur: 4,
        });
        let img = rasterize("Terminal", style).unwrap();
        let shadow = img.shadow.as_ref().expect("a shadow was asked for");
        let [w, h] = img.size;
        assert!(
            shadow.size[0] > w && shadow.size[1] > h,
            "{:?}",
            shadow.size
        );
        assert_eq!(
            shadow.rgba.len(),
            (shadow.size[0] * shadow.size[1] * 4) as usize
        );
        // The text image lies inside the shadow image.
        assert!(shadow.origin[0] < 0 && shadow.origin[1] < 0);
        assert!(shadow.origin[0] + shadow.size[0] as i32 > w as i32);
        assert!(shadow.origin[1] + shadow.size[1] as i32 > h as i32);
        // Blurred: soft values, no value above the text's, and an empty outer ring.
        let s_alpha: Vec<u8> = shadow.rgba.chunks(4).map(|p| p[3]).collect();
        let soft = s_alpha.iter().filter(|&&a| a > 0 && a < 255).count();
        let solid = alpha_of(&img).iter().filter(|&&a| a == 255).count();
        assert!(soft > 0);
        assert!(s_alpha.iter().filter(|&&a| a == 255).count() < solid);
        assert!(shadow.rgba.chunks(4).all(|p| p[..3] == [255, 255, 255]));
        assert_eq!(s_alpha[0], 0);
        assert_eq!(*s_alpha.last().unwrap(), 0);
        // The blur keeps the energy: the summed coverage stays within a few percent.
        let before: f32 = alpha_of(&img).iter().map(|&a| f32::from(a)).sum();
        let after: f32 = s_alpha.iter().map(|&a| f32::from(a)).sum();
        assert!((after / before - 1.0).abs() < 0.05, "{before} -> {after}");
    }

    #[test]
    fn a_shadow_without_blur_is_the_shifted_text() {
        let style = TextStyle::semibold(14).with_shadow(Shadow {
            offset: [2, 3],
            blur: 0,
        });
        let img = rasterize("Dock", style).unwrap();
        let shadow = img.shadow.unwrap();
        assert_eq!(shadow.size, img.size);
        assert_eq!(shadow.origin, [2, 3]);
        assert_eq!(shadow.rgba, img.rgba);
    }
}

//! CPU text: GDI draws white glyphs into a DIB section, and the coverage becomes the alpha of a
//! straight-alpha RGBA image. A label is one such image used as a quad's image, with the quad's
//! fill as the text colour, so the image is white and is never redrawn for a colour change.
//!
//! The face is JetBrainsMono Nerd Font Mono, bundled in `fonts/` and loaded for this process only
//! (`AddFontMemResourceEx`, nothing is installed); Segoe UI replaces it, with a warning, when
//! GDI refuses the data. A monospaced face keeps the pixel advance of every glyph equal at small
//! sizes, which hinted proportional faces do not (their rounded advances give uneven gaps).
//!
//! A [`TextStyle`] says how: pixel height, [`Weight`], an optional width limit (the line ends
//! in an ellipsis when it does not fit) and an optional [`Shadow`]. The shadow is a second,
//! blurred coverage image ([`ShadowImage`]) that the caller draws first, tinted dark.
//! [`measure`] gives the size [`rasterize`] would produce, for layout.
//!
//! GDI rather than DirectWrite: one line of solid-colour text needs coverage and nothing else.
//! GDI does that with the `Win32_Graphics_Gdi` feature the workspace already has; DirectWrite
//! would add COM, a bitmap render target and several `windows` features for the same mask.
//!
//! Crispness at 10 to 13 px: the font is asked for in natural-width ClearType quality, which GDI
//! draws with 3x horizontal resolution and hinted stems. The three sub-pixel coverages are
//! averaged into one, so the result is plain grayscale (no coloured fringes that belong to one
//! background colour). The classic grayscale quality (`ANTIALIASED_QUALITY`) snaps both axes to
//! whole pixels, which gives ragged stems and uneven weights at these sizes.

use std::fmt;
use std::sync::OnceLock;

use windows::{
    core::{w, PCWSTR},
    Win32::{
        Foundation::COLORREF,
        Graphics::Gdi::{
            AddFontMemResourceEx, CreateCompatibleDC, CreateDIBSection, GdiFlush, GetTextFaceW,
            SetBkMode, SetTextColor, TextOutW, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
            CLEARTYPE_NATURAL_QUALITY, DIB_RGB_COLORS, FONT_QUALITY, FW_BOLD, FW_REGULAR,
            FW_SEMIBOLD, TRANSPARENT,
        },
    },
};

mod gdi;
mod layout;
mod shadow;

use gdi::{create_font_in, Context, Dc, Owned, Selection};
use layout::layout;
use shadow::{shadow_image, white_with_alpha};

/// Transparent pixels around the glyphs, so antialiased edges and overhangs are not clipped.
const PAD: i32 = 2;

/// `CLEARTYPE_NATURAL_QUALITY` as the `FONT_QUALITY` the font call takes (the `windows` crate lists the constant
/// as a bare number).
const FONT_QUALITY_NATURAL: FONT_QUALITY = FONT_QUALITY(CLEARTYPE_NATURAL_QUALITY as u8);

/// The horizontal ellipsis character, U+2026.
const ELLIPSIS: u16 = 0x2026;

/// The largest em height GDI is asked for.
const MAX_PX: u32 = 512;

/// The largest shadow blur radius, in pixels.
const MAX_BLUR: u32 = 64;

/// The face a label was drawn in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Face {
    /// JetBrainsMono Nerd Font Mono, the face asked for: bundled in this crate (`fonts/`) and loaded for this process
    /// only.
    JetBrainsMono,
    /// Segoe UI, because the bundled face could not be loaded.
    SegoeUi,
    /// The system's default face at the same height, because GDI refused both.
    SystemDefault,
}

/// The weight of a label's font.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Weight {
    /// Regular (400): window titles, the clock, dock labels, secondary text.
    Regular,
    /// Semibold (600): app names.
    Semibold,
    /// Bold (700): the "dbb" monogram.
    Bold,
}

impl Weight {
    fn gdi(self) -> i32 {
        match self {
            Self::Regular => FW_REGULAR.0 as i32,
            Self::Semibold => FW_SEMIBOLD.0 as i32,
            Self::Bold => FW_BOLD.0 as i32,
        }
    }
}

/// The bundled font files (JetBrainsMono Nerd Font Mono v3.5.1, SIL OFL 1.1, see `THIRD_PARTY_NOTICES.md`), in
/// [`Weight`] order (regular, semibold, bold). Public so egui windows can use the bars' font.
pub const FONT_FILES: [&[u8]; 3] = [
    include_bytes!("../../fonts/JetBrainsMonoNerdFontMono-Regular.ttf"),
    include_bytes!("../../fonts/JetBrainsMonoNerdFontMono-SemiBold.ttf"),
    include_bytes!("../../fonts/JetBrainsMonoNerdFontMono-Bold.ttf"),
];

/// The face name the owner asked for. GDI knows the files by their legacy family names (name ID 1), below; the long
/// name is the typographic family (name ID 16), which GDI does not look up.
const FONT_NAME: &str = "JetBrainsMono Nerd Font Mono";
/// GDI family of the Regular (400) and Bold (700) files.
const MONO_FAMILY: PCWSTR = w!("JetBrainsMono NFM");
/// GDI family of the SemiBold file, which is a family of its own (its style is "Regular" at weight 600).
const MONO_SEMIBOLD_FAMILY: PCWSTR = w!("JetBrainsMono NFM SemiBold");

/// The GDI family for the bundled font in `weight`.
fn mono_family(weight: Weight) -> PCWSTR {
    match weight {
        Weight::Semibold => MONO_SEMIBOLD_FAMILY,
        Weight::Regular | Weight::Bold => MONO_FAMILY,
    }
}

/// Whether the bundled font is usable: loaded once per process on first use (no system install: the fonts live in this
/// process only and go with it). `false` after a warning when GDI refuses the data or maps a name to another face.
fn mono_available() -> bool {
    static AVAILABLE: OnceLock<bool> = OnceLock::new();
    *AVAILABLE.get_or_init(|| match load_mono() {
        Ok(()) => true,
        Err(why) => {
            log::warn!("{FONT_NAME} unavailable ({why}); text falls back to Segoe UI");
            false
        }
    })
}

fn load_mono() -> Result<(), String> {
    for (bytes, name) in FONT_FILES.iter().zip(["Regular", "SemiBold", "Bold"]) {
        let mut count = 0u32;
        let len = u32::try_from(bytes.len()).map_err(|_| format!("{name}: too big"))?;
        // SAFETY: `bytes` is static data that lives as long as the process; the call registers it for this process and
        // writes the number of fonts found into `count`.
        let handle =
            unsafe { AddFontMemResourceEx(bytes.as_ptr().cast(), len, None, &raw mut count) };
        if handle.is_invalid() || count == 0 {
            return Err(format!("AddFontMemResourceEx refused {name}"));
        }
    }
    // GDI substitutes another face, without an error, for a family name it does not know: ask each weight for the face
    // it was given.
    // SAFETY: plain GDI calls on a DC made here; the guards drop in reverse order of creation.
    let dc = unsafe { CreateCompatibleDC(None) };
    if dc.is_invalid() {
        return Err("no device context".into());
    }
    let dc = Dc(dc);
    for weight in [Weight::Regular, Weight::Semibold, Weight::Bold] {
        let family = mono_family(weight);
        let font = create_font_in(family, weight, 12).ok_or("CreateFontW failed")?;
        let _selected = Selection::select(dc.0, font.0);
        let mut buf = [0u16; 64];
        // SAFETY: `buf` is a live local the call writes into.
        let n = unsafe { GetTextFaceW(dc.0, Some(&mut buf)) };
        let got = String::from_utf16_lossy(&buf[..(n.max(1) as usize - 1).min(buf.len())]);
        // SAFETY: `family` is a NUL-terminated static string.
        let want = unsafe { family.to_string() }.unwrap_or_default();
        if !got.eq_ignore_ascii_case(&want) {
            return Err(format!("GDI gave {got:?} for {want:?}"));
        }
    }
    Ok(())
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

/// The size [`rasterize`] would give `text` in `style`, without drawing it, for layout. The
/// shadow is not part of it.
pub fn measure(text: &str, style: impl Into<TextStyle>) -> Result<TextMetrics, TextError> {
    let style = style.into();
    let state = gdi::lock();
    if let Some(known) = state.measure_of(text, &style) {
        return Ok(known);
    }
    let mut ctx = Context::open(state, &style)?;
    let layout = layout(&ctx, text, style.max_width)?;
    let [w, h] = layout.image_size();
    let metrics = TextMetrics {
        size: [w as u32, h as u32],
        truncated: layout.truncated,
    };
    ctx.remember(text, &style, metrics);
    Ok(metrics)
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
    let dc = ctx.dc;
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

    // A new DIB section is zeroed: black. White text on it leaves the coverage in the colour
    // channels: the three sub-pixel coverages with ClearType, three equal values without.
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
    let alpha: Vec<u8> = bgra
        .as_chunks::<4>()
        .0
        .iter()
        .map(|p| ((u16::from(p[0]) + u16::from(p[1]) + u16::from(p[2]) + 1) / 3) as u8)
        .collect();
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

#[cfg(test)]
mod tests;

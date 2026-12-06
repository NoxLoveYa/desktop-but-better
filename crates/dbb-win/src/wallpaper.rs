//! What the desktop wallpaper looks like under a strip of a monitor, as one number: the mean luma (0 black to 1 white).
//!
//! The top bar has no background of its own (macOS style), so its text must be light over a dark wallpaper and dark
//! over a light one. Windows can say which picture is on a monitor and how it is placed (`IDesktopWallpaper`); this
//! module reads that, decodes the picture (Microsoft's documented placement modes, our own mapping) and averages the
//! pixels the strip covers.
//!
//! * The mapping from a screen pixel to a pixel of the picture ([`source_point`]) and the average over a strip
//!   ([`strip_luma`]) are pure and tested here.
//! * [`sample`] does it for real: COM, file, decode. It takes tens of milliseconds to seconds for a large picture, so
//!   call it from a worker thread, never the UI thread.
//!
//! What it cannot read gives [`Sample::Unavailable`] with the reason: a slideshow caught between pictures, a live or
//! animated wallpaper program, Spotlight, a picture format the decoder does not know (HEIC, AVIF, JPEG XR, WebP).

use std::path::PathBuf;

use windows::{
    core::PCWSTR,
    Win32::{
        Foundation::{COLORREF, RECT},
        System::Com::{
            CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL,
            COINIT_APARTMENTTHREADED,
        },
        UI::{
            Shell::{DesktopWallpaper, IDesktopWallpaper},
            WindowsAndMessaging::{
                GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN,
                SM_YVIRTUALSCREEN,
            },
        },
    },
};

use crate::backdrop::Rect;

/// How the picture is placed on the desktop (`DESKTOP_WALLPAPER_POSITION`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Position {
    Center,
    Tile,
    Stretch,
    /// The whole picture, as large as fits; the rest shows the background colour.
    Fit,
    /// The picture covers the monitor, cropped on one axis.
    Fill,
    /// One picture over every monitor (the virtual desktop), like [`Position::Fill`] there.
    Span,
}

impl Position {
    /// From the value `IDesktopWallpaper::GetPosition` returns (0 center, 1 tile, 2 stretch, 3 fit, 4 fill, 5 span).
    pub fn from_raw(v: i32) -> Option<Self> {
        Some(match v {
            0 => Self::Center,
            1 => Self::Tile,
            2 => Self::Stretch,
            3 => Self::Fit,
            4 => Self::Fill,
            5 => Self::Span,
            _ => return None,
        })
    }
}

/// Luma of straight sRGB bytes, gamma encoded, Rec. 709 weights, 0 to 1.
pub fn luma([r, g, b]: [u8; 3]) -> f32 {
    (0.2126 * f32::from(r) + 0.7152 * f32::from(g) + 0.0722 * f32::from(b)) / 255.0
}

/// A picture, as far as the average needs it.
pub trait Pixels {
    fn size(&self) -> [u32; 2];
    /// Luma (0 to 1) of the pixel at `x`, `y`, both inside [`Pixels::size`].
    fn luma_at(&self, x: u32, y: u32) -> f32;
}

/// Where a point of the area the picture is laid over falls in the picture, in picture pixels; `None` where the
/// picture does not reach and the background colour shows. `area` is the monitor, or the virtual desktop for
/// [`Position::Span`]; `p` is relative to its top-left corner.
pub fn source_point(
    position: Position,
    image: [u32; 2],
    area: [u32; 2],
    p: [f32; 2],
) -> Option<[f32; 2]> {
    let (iw, ih) = (image[0].max(1) as f32, image[1].max(1) as f32);
    let (aw, ah) = (area[0].max(1) as f32, area[1].max(1) as f32);
    // The picture drawn at scale `s`, its top-left at `o` in the area.
    let placed = |s: f32, o: [f32; 2]| {
        let (u, v) = ((p[0] - o[0]) / s, (p[1] - o[1]) / s);
        (u >= 0.0 && v >= 0.0 && u < iw && v < ih).then_some([u, v])
    };
    let centred = |s: f32| [(aw - iw * s) / 2.0, (ah - ih * s) / 2.0];
    match position {
        Position::Stretch => placed_axes(p, [aw / iw, ah / ih], iw, ih),
        Position::Center => placed(1.0, centred(1.0)),
        Position::Fit => {
            let s = (aw / iw).min(ah / ih);
            placed(s, centred(s))
        }
        Position::Fill | Position::Span => {
            let s = (aw / iw).max(ah / ih);
            placed(s, centred(s))
        }
        Position::Tile => Some([p[0].rem_euclid(iw), p[1].rem_euclid(ih)]),
    }
}

/// Stretch: each axis has its own scale.
fn placed_axes(p: [f32; 2], s: [f32; 2], iw: f32, ih: f32) -> Option<[f32; 2]> {
    let (u, v) = (p[0] / s[0], p[1] / s[1]);
    (u >= 0.0 && v >= 0.0 && u < iw && v < ih).then_some([u, v])
}

/// Mean luma of the strip `x0..x1` by `y0..y1` of the area (`area` as in [`source_point`]), from a grid of samples
/// (at most 160 columns and 6 rows: a monitor's worth of picture does not need every pixel). Points the picture does
/// not cover count as `background` (the luma of the background colour); no picture at all is `background` everywhere.
pub fn strip_luma(
    pixels: Option<&dyn Pixels>,
    position: Position,
    background: f32,
    area: [u32; 2],
    strip: [i32; 4],
) -> f32 {
    let [x0, y0, x1, y1] = strip;
    let (w, h) = ((x1 - x0).max(1), (y1 - y0).max(1));
    let Some(pixels) = pixels else {
        return background;
    };
    let image = pixels.size();
    if image[0] == 0 || image[1] == 0 {
        return background;
    }
    let cols = (w / 8).clamp(8, 160);
    let rows = (h / 6).clamp(2, 6);
    let mut sum = 0.0f64;
    for r in 0..rows {
        let y = y0 as f32 + (r as f32 + 0.5) * h as f32 / rows as f32;
        for c in 0..cols {
            let x = x0 as f32 + (c as f32 + 0.5) * w as f32 / cols as f32;
            sum += f64::from(match source_point(position, image, area, [x, y]) {
                Some([u, v]) => {
                    pixels.luma_at((u as u32).min(image[0] - 1), (v as u32).min(image[1] - 1))
                }
                None => background,
            });
        }
    }
    (sum / f64::from(cols * rows)) as f32
}

/// What the system says about the wallpaper of one monitor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Wallpaper {
    /// The picture file; `None` for a solid colour.
    pub path: Option<PathBuf>,
    pub position: Position,
    /// The background colour (shows behind a picture that does not cover the monitor, or alone).
    pub background: [u8; 3],
}

/// The result of [`sample`] for one monitor.
#[derive(Clone, Debug, PartialEq)]
pub enum Sample {
    /// A picture was read: the mean luma under the strip.
    Picture {
        luma: f32,
        path: PathBuf,
        position: Position,
    },
    /// A solid colour wallpaper.
    Colour { luma: f32 },
    /// The wallpaper could not be read; the caller falls back to the Windows theme.
    Unavailable(String),
}

impl Sample {
    /// The mean luma, when there is one.
    pub fn luma(&self) -> Option<f32> {
        match self {
            Self::Picture { luma, .. } | Self::Colour { luma } => Some(*luma),
            Self::Unavailable(_) => None,
        }
    }
}

/// The picture as luma bytes.
struct Grey {
    size: [u32; 2],
    data: Vec<u8>,
}

impl Pixels for Grey {
    fn size(&self) -> [u32; 2] {
        self.size
    }

    fn luma_at(&self, x: u32, y: u32) -> f32 {
        f32::from(self.data[(y * self.size[0] + x) as usize]) / 255.0
    }
}

/// The mean luma of the wallpaper under the top strip of `monitor` (virtual-desktop pixels, `strip_h` tall, as wide as
/// the monitor). Initialises COM for the calling thread; blocks on the file and the decoder.
pub fn sample(monitor: Rect, strip_h: i32) -> Sample {
    let info = match read(monitor) {
        Ok(i) => i,
        Err(e) => return Sample::Unavailable(e),
    };
    let background = luma(info.background);
    let Some(path) = info.path else {
        return Sample::Colour { luma: background };
    };
    let grey = match decode(&path) {
        Ok(g) => g,
        Err(e) => return Sample::Unavailable(format!("{}: {e}", path.display())),
    };
    let desktop = virtual_desktop();
    let (area, origin) = match info.position {
        Position::Span => (
            desktop,
            [monitor.left - desktop.left, monitor.top - desktop.top],
        ),
        _ => (monitor, [0, 0]),
    };
    let area_size = [area.width().max(1) as u32, area.height().max(1) as u32];
    let strip = [
        origin[0],
        origin[1],
        origin[0] + monitor.width(),
        origin[1] + strip_h.max(1),
    ];
    let luma = strip_luma(Some(&grey), info.position, background, area_size, strip);
    Sample::Picture {
        luma,
        path,
        position: info.position,
    }
}

/// The part of a monitor [`crop`] shows, as `[x0, y0, x1, y1]` in monitor pixels: centred, `width_frac` of the monitor
/// wide, as tall as `aspect` (width over height) says, its bottom a little above the monitor's bottom edge, where a dock
/// sits. The height is capped at the monitor's.
pub fn crop_area(monitor: [u32; 2], aspect: f32, width_frac: f32) -> [f32; 4] {
    let (mw, mh) = (monitor[0].max(1) as f32, monitor[1].max(1) as f32);
    let aspect = if aspect.is_finite() && aspect > 0.0 {
        aspect
    } else {
        1.0
    };
    let mut w = mw * width_frac.clamp(0.05, 1.0);
    let mut h = w / aspect;
    if h > mh {
        h = mh;
        w = h * aspect;
    }
    let bottom = (mh - 24.0).max(h);
    let x0 = (mw - w) / 2.0;
    [x0, bottom - h, x0 + w, bottom]
}

/// A crop of the wallpaper as `monitor` shows it, resampled to `out` px (straight RGBA8, rows from the top, `out[0] *
/// out[1] * 4` bytes), for the settings window's preview. The region is [`crop_area`] with `out`'s aspect. Where the
/// picture does not reach, the background colour shows. Initialises COM for the calling thread; decodes the whole file,
/// so call it from a worker thread.
pub fn crop(monitor: Rect, out: [u32; 2], width_frac: f32) -> Result<Vec<u8>, String> {
    let (ow, oh) = (out[0].max(1), out[1].max(1));
    let info = read(monitor)?;
    let desktop = virtual_desktop();
    let (area, origin) = match info.position {
        Position::Span => (
            desktop,
            [monitor.left - desktop.left, monitor.top - desktop.top],
        ),
        _ => (monitor, [0, 0]),
    };
    let area_size = [area.width().max(1) as u32, area.height().max(1) as u32];
    let picture = match &info.path {
        Some(path) => Some(decode_rgba(path).map_err(|e| format!("{}: {e}", path.display()))?),
        None => None,
    };
    let region = crop_area(
        [
            monitor.width().max(1) as u32,
            monitor.height().max(1) as u32,
        ],
        ow as f32 / oh as f32,
        width_frac,
    );
    let mut rgba = Vec::with_capacity((ow * oh * 4) as usize);
    for y in 0..oh {
        for x in 0..ow {
            // Four samples per pixel (a box filter, good enough for a picture shown smaller than it is).
            let mut sum = [0.0f32; 3];
            for (dx, dy) in [(0.25, 0.25), (0.75, 0.25), (0.25, 0.75), (0.75, 0.75)] {
                let p = [
                    origin[0] as f32
                        + region[0]
                        + (x as f32 + dx) * (region[2] - region[0]) / ow as f32,
                    origin[1] as f32
                        + region[1]
                        + (y as f32 + dy) * (region[3] - region[1]) / oh as f32,
                ];
                let c = match &picture {
                    Some(img) => {
                        match source_point(info.position, [img.width(), img.height()], area_size, p)
                        {
                            Some([u, v]) => {
                                let px = img
                                    .get_pixel(
                                        (u as u32).min(img.width() - 1),
                                        (v as u32).min(img.height() - 1),
                                    )
                                    .0;
                                [px[0], px[1], px[2]]
                            }
                            None => info.background,
                        }
                    }
                    None => info.background,
                };
                for (s, v) in sum.iter_mut().zip(c) {
                    *s += f32::from(v);
                }
            }
            rgba.extend(sum.map(|s| (s / 4.0).round() as u8));
            rgba.push(255);
        }
    }
    Ok(rgba)
}

fn decode_rgba(path: &std::path::Path) -> Result<image::RgbaImage, String> {
    let img = image::ImageReader::open(path)
        .map_err(|e| e.to_string())?
        .with_guessed_format()
        .map_err(|e| e.to_string())?
        .decode()
        .map_err(|e| e.to_string())?;
    Ok(img.to_rgba8())
}

fn decode(path: &std::path::Path) -> Result<Grey, String> {
    // The file may have no extension (`TranscodedWallpaper`), so the format comes from the content.
    let img = image::ImageReader::open(path)
        .map_err(|e| e.to_string())?
        .with_guessed_format()
        .map_err(|e| e.to_string())?
        .decode()
        .map_err(|e| e.to_string())?;
    let g = img.to_luma8();
    Ok(Grey {
        size: [g.width(), g.height()],
        data: g.into_raw(),
    })
}

fn virtual_desktop() -> Rect {
    // SAFETY: plain calls.
    let (x, y, w, h) = unsafe {
        (
            GetSystemMetrics(SM_XVIRTUALSCREEN),
            GetSystemMetrics(SM_YVIRTUALSCREEN),
            GetSystemMetrics(SM_CXVIRTUALSCREEN),
            GetSystemMetrics(SM_CYVIRTUALSCREEN),
        )
    };
    Rect {
        left: x,
        top: y,
        right: x + w,
        bottom: y + h,
    }
}

/// Balances `CoInitializeEx` when it succeeded.
struct Com(bool);

impl Com {
    fn enter() -> Self {
        // SAFETY: paired with `CoUninitialize` in `drop` when it succeeded (S_OK or S_FALSE).
        Self(unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok())
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: balances the successful `CoInitializeEx` of `enter`.
            unsafe { CoUninitialize() };
        }
    }
}

/// Takes a COM string (`PWSTR`) the system allocated, frees it and returns it as text.
fn take_string(p: windows::core::PWSTR) -> String {
    if p.is_null() {
        return String::new();
    }
    // SAFETY: `p` is a NUL-terminated string from the system; freed once, after the copy.
    let s = unsafe { p.to_string() }.unwrap_or_default();
    // SAFETY: allocated with `CoTaskMemAlloc` by the callee.
    unsafe { CoTaskMemFree(Some(p.0.cast())) };
    s
}

fn overlap(a: Rect, b: &RECT) -> i64 {
    let w = (a.right.min(b.right) - a.left.max(b.left)).max(0);
    let h = (a.bottom.min(b.bottom) - a.top.max(b.top)).max(0);
    i64::from(w) * i64::from(h)
}

/// `IDesktopWallpaper` for the monitor that covers `monitor` most; with no match (or one picture for all) the call
/// without a monitor id.
fn read(monitor: Rect) -> Result<Wallpaper, String> {
    let _com = Com::enter();
    // SAFETY: COM calls on an interface made here; strings are freed by `take_string`.
    unsafe {
        let wp: IDesktopWallpaper = CoCreateInstance(&DesktopWallpaper, None, CLSCTX_ALL)
            .map_err(|e| format!("IDesktopWallpaper: {e}"))?;
        let mut best: Option<(i64, String)> = None;
        for i in 0..wp.GetMonitorDevicePathCount().unwrap_or(0) {
            let Ok(id) = wp.GetMonitorDevicePathAt(i) else {
                continue;
            };
            let id = take_string(id);
            let wide: Vec<u16> = id.encode_utf16().chain(std::iter::once(0)).collect();
            let Ok(r) = wp.GetMonitorRECT(PCWSTR(wide.as_ptr())) else {
                continue;
            };
            let o = overlap(monitor, &r);
            if o > 0 && best.as_ref().is_none_or(|(b, _)| o > *b) {
                best = Some((o, id));
            }
        }
        let wide: Option<Vec<u16>> =
            best.map(|(_, id)| id.encode_utf16().chain(std::iter::once(0)).collect());
        let id = wide.as_ref().map_or(PCWSTR::null(), |w| PCWSTR(w.as_ptr()));
        let path = take_string(
            wp.GetWallpaper(id)
                .map_err(|e| format!("GetWallpaper: {e}"))?,
        );
        let position = wp.GetPosition().map_err(|e| format!("GetPosition: {e}"))?;
        let COLORREF(bg) = wp
            .GetBackgroundColor()
            .map_err(|e| format!("GetBackgroundColor: {e}"))?;
        let position = Position::from_raw(position.0)
            .ok_or_else(|| format!("unknown wallpaper position {}", position.0))?;
        let background = [
            (bg & 0xFF) as u8,
            ((bg >> 8) & 0xFF) as u8,
            ((bg >> 16) & 0xFF) as u8,
        ];
        let path = (!path.is_empty()).then(|| PathBuf::from(path));
        Ok(Wallpaper {
            path,
            position,
            background,
        })
    }
}

#[cfg(test)]
mod tests;

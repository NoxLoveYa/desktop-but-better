//! One icon from the shell: `IShellItemImageFactory::GetImage` and the read of its bitmap.

use windows::{
    core::{Interface, PCWSTR},
    Win32::{
        Foundation::{E_FAIL, SIZE},
        Graphics::Gdi::{
            DeleteObject, GetDC, GetDIBits, GetObjectW, ReleaseDC, BITMAP, BITMAPINFO,
            BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HGDIOBJ,
        },
        System::Com::IBindCtx,
        UI::{
            Shell::{
                IShellItem, IShellItemImageFactory, SHCreateItemFromParsingName, SHDefExtractIconW,
                SIIGBF, SIIGBF_ICONONLY, SIIGBF_INCACHEONLY, SIIGBF_THUMBNAILONLY,
            },
            WindowsAndMessaging::{DestroyIcon, HICON},
        },
    },
};

use super::{bgra_to_premultiplied_rgba, type_icon::read_icon, IconImage};

pub(super) fn render(names: &[String], px: u32) -> Option<IconImage> {
    for name in names {
        match render_one(name, px, SIIGBF_ICONONLY) {
            Ok(i) => return Some(i),
            Err(e) => log::debug!("icon {name} at {px} px: {e}"),
        }
    }
    None
}

/// The `GetImage` flags of a thumbnail (docs/dock-extras.md 4.4): the content's thumbnail only; a cloud placeholder adds
/// `INCACHEONLY`, so asking never makes the provider download the file.
pub(super) fn thumb_flags(placeholder: bool) -> SIIGBF {
    if placeholder {
        SIIGBF_THUMBNAILONLY | SIIGBF_INCACHEONLY
    } else {
        SIIGBF_THUMBNAILONLY
    }
}

/// Whether a failed thumbnail may fall back to the file's own icon. Not for a cloud placeholder: the icon of an `.exe`,
/// `.ico` or `.lnk` is read from inside the file, which would download it. The cell draws the type icon then.
pub(super) fn icon_fallback_allowed(placeholder: bool) -> bool {
    !placeholder
}

/// The thumbnail of the file `path` at `px`, else (no handler, or a placeholder whose thumbnail is not cached) its
/// icon, except for a placeholder ([`icon_fallback_allowed`]). `None` when the shell has neither.
pub(super) fn render_thumb(path: &str, px: u32, placeholder: bool) -> Option<IconImage> {
    let first = render_one(path, px, thumb_flags(placeholder));
    match first {
        Ok(i) => Some(i),
        Err(e) => {
            log::debug!("thumbnail {path} at {px} px: {e}");
            if icon_fallback_allowed(placeholder) {
                render(&[path.to_string()], px)
            } else {
                None
            }
        }
    }
}

/// The icon `index` of the file `path` (a negative index is a resource id) at `px`: `SHDefExtractIconW`. `None` when
/// the file or the icon is missing.
pub(super) fn render_resource(path: &str, index: i32, px: u32) -> Option<IconImage> {
    let wide: Vec<u16> = path.encode_utf16().chain(Some(0)).collect();
    let mut icon = HICON::default();
    // SAFETY: `wide` is NUL-terminated and outlives the call; `icon` is a live local. The size's low word is the large
    // icon's size, the high word (the small icon, not asked for) stays 0.
    let got =
        unsafe { SHDefExtractIconW(PCWSTR(wide.as_ptr()), index, 0, Some(&mut icon), None, px) };
    if got.is_err() || icon.is_invalid() {
        log::debug!("resource icon {path},{index} at {px} px: {got:?}");
        return None;
    }
    let image = read_icon(icon);
    // SAFETY: the icon is ours (`SHDefExtractIconW` hands it over) and no longer used.
    let _ = unsafe { DestroyIcon(icon) };
    image.ok()
}

fn render_one(name: &str, px: u32, flags: SIIGBF) -> windows::core::Result<IconImage> {
    let wide: Vec<u16> = name.encode_utf16().chain(Some(0)).collect();
    // SAFETY: `wide` is NUL-terminated and outlives the call.
    let item: IShellItem =
        unsafe { SHCreateItemFromParsingName(PCWSTR(wide.as_ptr()), None::<&IBindCtx>) }?;
    let factory: IShellItemImageFactory = item.cast()?;
    let side = px as i32;
    // SAFETY: a plain COM call. Callers pass ICONONLY for the icon (never a thumbnail of the content) or the thumbnail
    // flags of [`thumb_flags`].
    let hbm = unsafe { factory.GetImage(SIZE { cx: side, cy: side }, flags) }?;
    let image = read_bitmap(hbm);
    // SAFETY: the bitmap is ours (`GetImage` hands over ownership) and no longer used.
    let _ = unsafe { DeleteObject(HGDIOBJ(hbm.0)) };
    image
}

fn read_bitmap(hbm: windows::Win32::Graphics::Gdi::HBITMAP) -> windows::core::Result<IconImage> {
    let (w, h, mut rgba) = read_bgra(hbm)?;
    bgra_to_premultiplied_rgba(&mut rgba);
    Ok(IconImage { w, h, rgba })
}

/// The width, the height and the 32 bit BGRA pixels (top-down, as the bitmap holds them) of `hbm`.
pub(super) fn read_bgra(
    hbm: windows::Win32::Graphics::Gdi::HBITMAP,
) -> windows::core::Result<(u32, u32, Vec<u8>)> {
    let mut bm = BITMAP::default();
    // SAFETY: `bm` is a BITMAP of the size passed.
    let got = unsafe {
        GetObjectW(
            HGDIOBJ(hbm.0),
            std::mem::size_of::<BITMAP>() as i32,
            Some((&mut bm as *mut BITMAP).cast()),
        )
    };
    if got == 0 || bm.bmWidth <= 0 || bm.bmHeight <= 0 {
        return Err(E_FAIL.into());
    }
    let (w, h) = (bm.bmWidth as u32, bm.bmHeight as u32);
    let mut rgba = vec![0u8; w as usize * h as usize * 4];
    let mut info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w as i32,
            biHeight: -(h as i32), // top-down
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    // SAFETY: the buffer holds `w * h` 32-bit pixels, as the header says; the screen DC is released right after.
    let lines = unsafe {
        let dc = GetDC(None);
        let lines = GetDIBits(
            dc,
            hbm,
            0,
            h,
            Some(rgba.as_mut_ptr().cast()),
            &mut info,
            DIB_RGB_COLORS,
        );
        ReleaseDC(None, dc);
        lines
    };
    if lines == 0 {
        return Err(E_FAIL.into());
    }
    Ok((w, h, rgba))
}

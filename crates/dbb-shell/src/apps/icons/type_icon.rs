//! The icon of a file type: what the shell shows for an extension, without a file. `SHGetFileInfoW` with
//! `SHGFI_USEFILEATTRIBUTES` looks the extension up in the registry and never touches the file system (the name does not
//! have to exist), and the system image list holds the picture at a few fixed sizes.

use windows::{
    core::PCWSTR,
    Win32::{
        Foundation::E_FAIL,
        Graphics::Gdi::{DeleteObject, HGDIOBJ},
        Storage::FileSystem::FILE_ATTRIBUTE_NORMAL,
        UI::{
            Controls::{IImageList, ILD_TRANSPARENT},
            Shell::{
                SHGetFileInfoW, SHGetImageList, SHFILEINFOW, SHGFI_SYSICONINDEX,
                SHGFI_USEFILEATTRIBUTES,
            },
            WindowsAndMessaging::{DestroyIcon, GetIconInfo, HICON, ICONINFO},
        },
    },
};

use super::{bgra_to_premultiplied_rgba, render::read_bgra, IconImage};

/// `SHIL_SMALL`, `SHIL_LARGE`, `SHIL_EXTRALARGE` and `SHIL_JUMBO`: the system image lists, 16, 32, 48 and 256 px.
const SHIL_SMALL: i32 = 1;
const SHIL_LARGE: i32 = 0;
const SHIL_EXTRALARGE: i32 = 2;
const SHIL_JUMBO: i32 = 4;

/// The system image list to draw an icon of `px` from: the smallest of the four sizes that is at least `px` (the jumbo
/// list for anything above 48). The icon is taken at that size and drawn by the caller at `px`.
pub(super) fn list_for(px: u32) -> i32 {
    match px {
        0..=16 => SHIL_SMALL,
        17..=32 => SHIL_LARGE,
        33..=48 => SHIL_EXTRALARGE,
        _ => SHIL_JUMBO,
    }
}

/// Sets the alpha of a BGRA image that has none from its 1 bit mask (as 32 bit BGRA: black is the icon, white is what
/// shows through) and clears the colour of the pixels that do. The old, mask-only icons that some programs still use.
pub(super) fn mask_to_alpha(bgra: &mut [u8], mask: &[u8]) {
    let (pixels, _) = bgra.as_chunks_mut::<4>();
    let (masks, _) = mask.as_chunks::<4>();
    for (p, m) in pixels.iter_mut().zip(masks) {
        if m[..3] == [0, 0, 0] {
            p[3] = 255;
        } else {
            *p = [0, 0, 0, 0];
        }
    }
}

/// The picture of the extension `ext` (`.docx`, already checked by `IconKey::for_type`) at the size of the image list
/// [`list_for`] picks for `px`. `None` when the shell has nothing for it.
pub(super) fn render_type(ext: &str, px: u32) -> Option<IconImage> {
    match render_type_inner(ext, px) {
        Ok(image) => Some(image),
        Err(e) => {
            log::debug!("type icon {ext} at {px} px: {e}");
            None
        }
    }
}

fn render_type_inner(ext: &str, px: u32) -> windows::core::Result<IconImage> {
    let wide: Vec<u16> = ext.encode_utf16().chain(Some(0)).collect();
    let mut info = SHFILEINFOW::default();
    // SAFETY: `wide` is NUL-terminated and outlives the call; `info` is the size passed. USEFILEATTRIBUTES: the name is
    // only looked at for its extension, the file system is never asked.
    let got = unsafe {
        SHGetFileInfoW(
            PCWSTR(wide.as_ptr()),
            FILE_ATTRIBUTE_NORMAL,
            Some(&mut info),
            size_of::<SHFILEINFOW>() as u32,
            SHGFI_SYSICONINDEX | SHGFI_USEFILEATTRIBUTES,
        )
    };
    if got == 0 {
        return Err(E_FAIL.into());
    }
    // SAFETY: a plain call; the list belongs to the system and the COM wrapper releases our reference.
    let list: IImageList = unsafe { SHGetImageList(list_for(px)) }?;
    // SAFETY: a plain call on the list; the icon is ours and destroyed below.
    let icon = unsafe { list.GetIcon(info.iIcon, ILD_TRANSPARENT.0) }?;
    let image = read_icon(icon);
    // SAFETY: `GetIcon` hands the icon over and nothing uses it any more.
    let _ = unsafe { DestroyIcon(icon) };
    image
}

/// The pixels of `icon`: its colour bitmap, with the alpha it carries, or from its mask when it carries none.
fn read_icon(icon: HICON) -> windows::core::Result<IconImage> {
    let mut parts = ICONINFO::default();
    // SAFETY: `parts` is a live local; the two bitmaps it receives are ours and deleted below.
    unsafe { GetIconInfo(icon, &mut parts) }?;
    let color = read_bgra(parts.hbmColor);
    let has_alpha = color
        .as_ref()
        .is_ok_and(|c| c.2.as_chunks::<4>().0.iter().any(|p| p[3] != 0));
    let mask = if !has_alpha {
        read_bgra(parts.hbmMask).ok()
    } else {
        None
    };
    for bitmap in [parts.hbmColor, parts.hbmMask] {
        // SAFETY: owned by us (`GetIconInfo`), not used after this.
        let _ = unsafe { DeleteObject(HGDIOBJ(bitmap.0)) };
    }
    let (w, h, mut bgra) = color?;
    if let Some((_, _, mask)) = mask.filter(|m| (m.0, m.1) == (w, h)) {
        mask_to_alpha(&mut bgra, &mask);
    }
    bgra_to_premultiplied_rgba(&mut bgra);
    Ok(IconImage { w, h, rgba: bgra })
}

#[cfg(test)]
mod tests;

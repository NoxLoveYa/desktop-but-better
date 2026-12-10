//! The icon of a file type: what the shell shows for an extension, without a file. `SHGetFileInfoW` with
//! `SHGFI_USEFILEATTRIBUTES` looks the extension up in the registry and never touches the file system (the name does not
//! have to exist), and the system image list holds the picture at a few fixed sizes.

use windows::{
    core::PCWSTR,
    Win32::{
        Foundation::E_FAIL,
        Graphics::Gdi::{DeleteObject, HGDIOBJ},
        Storage::FileSystem::{
            FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_NORMAL, FILE_FLAGS_AND_ATTRIBUTES,
        },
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

/// `SHIL_SMALL`, `SHIL_LARGE`, `SHIL_EXTRALARGE` and `SHIL_JUMBO`: the system image lists. At 100 % scale they are 16, 32,
/// 48 and 256 px; the first three follow the system DPI in a DPI-aware process (at 150 % the large list is 48 px), the
/// jumbo list is always 256 px.
const SHIL_SMALL: i32 = 1;
const SHIL_LARGE: i32 = 0;
const SHIL_EXTRALARGE: i32 = 2;
const SHIL_JUMBO: i32 = 4;

/// The size a picture the shell has no 256 px version of takes in the jumbo list's corner: the extra large list's size
/// at 100 % scale.
const CORNER: u32 = 48;

/// The system image list to draw an icon of `px` from: the smallest of the four sizes that is at least `px`, taking the
/// sizes at 100 % scale (the jumbo list for anything above 48). The icon is taken at that size and drawn by the caller
/// at `px`.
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
    match render_type_inner(ext, FILE_ATTRIBUTE_NORMAL, px) {
        Ok(image) => Some(image),
        Err(e) => {
            log::debug!("type icon {ext} at {px} px: {e}");
            None
        }
    }
}

/// The generic folder icon at the size of the image list [`list_for`] picks for `px`: the shell's picture of a
/// directory, looked up by attribute alone (the name is a stand-in; no folder is touched). `None` when the shell has none.
pub(super) fn render_folder(px: u32) -> Option<IconImage> {
    match render_type_inner("folder", FILE_ATTRIBUTE_DIRECTORY, px) {
        Ok(image) => Some(image),
        Err(e) => {
            log::debug!("folder icon at {px} px: {e}");
            None
        }
    }
}

fn render_type_inner(
    name: &str,
    attributes: FILE_FLAGS_AND_ATTRIBUTES,
    px: u32,
) -> windows::core::Result<IconImage> {
    let wide: Vec<u16> = name.encode_utf16().chain(Some(0)).collect();
    let mut info = SHFILEINFOW::default();
    // SAFETY: `wide` is NUL-terminated and outlives the call; `info` is the size passed. USEFILEATTRIBUTES: the name is
    // only looked at for its extension (or, for a directory, not at all), the file system is never asked.
    let got = unsafe {
        SHGetFileInfoW(
            PCWSTR(wide.as_ptr()),
            attributes,
            Some(&mut info),
            size_of::<SHFILEINFOW>() as u32,
            SHGFI_SYSICONINDEX | SHGFI_USEFILEATTRIBUTES,
        )
    };
    if got == 0 {
        return Err(E_FAIL.into());
    }
    let wanted = list_for(px);
    let image = read_from_list(wanted, info.iIcon)?;
    // Many types have no 256 px picture: the jumbo list then returns a 256 px image with the small one in its top left
    // corner. That one is read from the extra large list instead.
    if wanted == SHIL_JUMBO && in_corner(&image.rgba, image.w, image.h) {
        return read_from_list(SHIL_EXTRALARGE, info.iIcon);
    }
    Ok(image)
}

/// The picture `index` of the system image list `list`.
fn read_from_list(list: i32, index: i32) -> windows::core::Result<IconImage> {
    // SAFETY: a plain call; the list belongs to the system and the COM wrapper releases our reference.
    let list: IImageList = unsafe { SHGetImageList(list) }?;
    // SAFETY: a plain call on the list; the icon is ours and destroyed below.
    let icon = unsafe { list.GetIcon(index, ILD_TRANSPARENT.0) }?;
    let image = read_icon(icon);
    // SAFETY: `GetIcon` hands the icon over and nothing uses it any more.
    let _ = unsafe { DestroyIcon(icon) };
    image
}

/// The box (left, top, right, bottom; right and bottom excluded) of the pixels of a `w` by `h` image of 4 byte pixels
/// (alpha last, BGRA or RGBA alike) whose alpha is not 0. `None`: the image is empty.
pub(super) fn opaque_box(pixels: &[u8], w: u32, h: u32) -> Option<(u32, u32, u32, u32)> {
    let mut found: Option<(u32, u32, u32, u32)> = None;
    if w == 0 {
        return found;
    }
    let rows = pixels
        .as_chunks::<4>()
        .0
        .chunks_exact(w as usize)
        .take(h as usize);
    for (y, row) in (0..).zip(rows) {
        for (x, p) in (0..).zip(row) {
            if p[3] != 0 {
                let (l, t, r, b) = found.unwrap_or((x, y, x + 1, y + 1));
                found = Some((l.min(x), t.min(y), r.max(x + 1), b.max(y + 1)));
            }
        }
    }
    found
}

/// The picture fits in the top left [`CORNER`] by [`CORNER`] pixels of an image that is larger than that: the shell had
/// no picture of that size and drew a smaller one in the corner. An empty image or one that is no larger than the corner
/// is not.
pub(super) fn in_corner(pixels: &[u8], w: u32, h: u32) -> bool {
    w > CORNER
        && h > CORNER
        && opaque_box(pixels, w, h)
            .is_some_and(|(_, _, right, bottom)| right <= CORNER && bottom <= CORNER)
}

/// The pixels of `icon`: its colour bitmap, with the alpha it carries, or from its mask when it carries none.
pub(super) fn read_icon(icon: HICON) -> windows::core::Result<IconImage> {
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

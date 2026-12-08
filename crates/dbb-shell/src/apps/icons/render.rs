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
        UI::Shell::{
            IShellItem, IShellItemImageFactory, SHCreateItemFromParsingName, SIIGBF_ICONONLY,
        },
    },
};

use super::{bgra_to_premultiplied_rgba, IconImage};

pub(super) fn render(names: &[String], px: u32) -> Option<IconImage> {
    for name in names {
        match render_one(name, px) {
            Ok(i) => return Some(i),
            Err(e) => log::debug!("icon {name} at {px} px: {e}"),
        }
    }
    None
}

fn render_one(name: &str, px: u32) -> windows::core::Result<IconImage> {
    let wide: Vec<u16> = name.encode_utf16().chain(Some(0)).collect();
    // SAFETY: `wide` is NUL-terminated and outlives the call.
    let item: IShellItem =
        unsafe { SHCreateItemFromParsingName(PCWSTR(wide.as_ptr()), None::<&IBindCtx>) }?;
    let factory: IShellItemImageFactory = item.cast()?;
    let side = px as i32;
    // SAFETY: a plain COM call. ICONONLY: the icon, never a thumbnail of the file's content.
    let hbm = unsafe { factory.GetImage(SIZE { cx: side, cy: side }, SIIGBF_ICONONLY) }?;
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

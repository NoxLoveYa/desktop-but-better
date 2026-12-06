//! The Windows clipboard, as text (`docs/settings-presets.md` 2.11): one attempt, no waiting loop. egui's own clipboard is
//! off in this window (`egui-winit` without default features), and a text of a few KB is not worth a crate.

use std::ffi::c_void;

use windows::Win32::{
    Foundation::{GlobalFree, HANDLE, HGLOBAL, HWND},
    System::{
        DataExchange::{
            CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, SetClipboardData,
        },
        Memory::{GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE},
    },
};

/// `CF_UNICODETEXT`, written as a number so no extra `windows` feature is needed.
const CF_UNICODETEXT: u32 = 13;
/// Reads at most this many UTF-16 units: a bit over the 64 KB the import accepts, so a longer text still reads as
/// "too long" and not as cut off.
const MAX_UNITS: usize = 64 * 1024 + 1;

const BUSY: &str = "The clipboard is busy; try again.";

/// The clipboard, open; closed when dropped.
struct Open;

impl Open {
    fn new(owner: isize) -> Result<Self, String> {
        let hwnd = (owner != 0).then_some(HWND(owner as *mut c_void));
        // SAFETY: plain Win32 call; the window handle is ours or null.
        unsafe { OpenClipboard(hwnd) }.map_err(|_| BUSY.to_string())?;
        Ok(Self)
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        // SAFETY: the clipboard was opened by `Open::new` on this thread.
        let _ = unsafe { CloseClipboard() };
    }
}

/// Puts `text` on the clipboard, replacing what is there.
pub fn set_text(owner: isize, text: &str) -> Result<(), String> {
    let units: Vec<u16> = text.encode_utf16().chain(Some(0)).collect();
    let bytes = units.len() * 2;
    let _open = Open::new(owner)?;
    let fail = |what: &str| format!("Could not copy to the clipboard ({what}).");
    // SAFETY: the buffer is `bytes` long, locked while it is written, and handed to the clipboard, which owns it after a
    // successful `SetClipboardData`; on failure it is freed here.
    unsafe {
        EmptyClipboard().map_err(|_| BUSY.to_string())?;
        let mem = GlobalAlloc(GMEM_MOVEABLE, bytes).map_err(|_| fail("out of memory"))?;
        let ptr = GlobalLock(mem).cast::<u16>();
        if ptr.is_null() {
            let _ = GlobalFree(Some(mem));
            return Err(fail("memory"));
        }
        std::ptr::copy_nonoverlapping(units.as_ptr(), ptr, units.len());
        let _ = GlobalUnlock(mem);
        if SetClipboardData(CF_UNICODETEXT, Some(HANDLE(mem.0))).is_err() {
            let _ = GlobalFree(Some(mem));
            return Err(fail("refused"));
        }
    }
    Ok(())
}

/// The text on the clipboard; empty when it holds none.
pub fn get_text(owner: isize) -> Result<String, String> {
    let _open = Open::new(owner)?;
    // SAFETY: the handle belongs to the clipboard and is only read, locked, within its reported size.
    unsafe {
        let Ok(handle) = GetClipboardData(CF_UNICODETEXT) else {
            return Ok(String::new());
        };
        let mem = HGLOBAL(handle.0);
        let ptr = GlobalLock(mem).cast::<u16>();
        if ptr.is_null() {
            return Ok(String::new());
        }
        let capacity = GlobalSize(mem) / 2;
        let units = std::slice::from_raw_parts(ptr, capacity.min(MAX_UNITS));
        let end = units.iter().position(|&u| u == 0).unwrap_or(units.len());
        let text = String::from_utf16_lossy(&units[..end]);
        let _ = GlobalUnlock(mem);
        Ok(text)
    }
}

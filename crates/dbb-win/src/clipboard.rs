//! Clipboard text, read and write (start-launcher.md §4.4, §8.4).
//!
//! One attempt, no waiting loop: another program may hold the clipboard open for a moment, and then the call reports it.
//! Both calls are blocking; call them on a worker. The shell has no clipboard owner window here, so each call opens the
//! clipboard through its own message-only window (never shown, never activated): `SetClipboardData` fails when the
//! clipboard owner is null. The window is gone when the call returns; the text stays on the clipboard.

use windows::{
    core::w,
    Win32::{
        Foundation::{GlobalFree, HANDLE, HGLOBAL, HWND},
        System::{
            DataExchange::{
                CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, SetClipboardData,
            },
            Memory::{GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE},
        },
        UI::WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, HWND_MESSAGE, WINDOW_EX_STYLE, WINDOW_STYLE,
        },
    },
};

/// `CF_UNICODETEXT`, written as a number so no extra `windows` feature is needed.
const CF_UNICODETEXT: u32 = 13;
const BUSY: &str = "The clipboard is busy; try again.";
const NO_WINDOW: &str = "Could not reach the clipboard (no window for it).";

/// The clipboard, open through a message-only owner window; closed and the window destroyed when dropped.
struct Open(HWND);

impl Open {
    fn new() -> Result<Self, String> {
        // SAFETY: the built-in `STATIC` class, no size, a message-only parent: the window is never shown.
        let owner = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("STATIC"),
                w!(""),
                WINDOW_STYLE(0),
                0,
                0,
                0,
                0,
                Some(HWND_MESSAGE),
                None,
                None,
                None,
            )
        }
        .map_err(|_| NO_WINDOW.to_string())?;
        // SAFETY: plain Win32 call; the window handle is ours.
        if unsafe { OpenClipboard(Some(owner)) }.is_err() {
            // SAFETY: the window was created above on this thread.
            let _ = unsafe { DestroyWindow(owner) };
            return Err(BUSY.to_string());
        }
        Ok(Self(owner))
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        // SAFETY: the clipboard was opened by `Open::new` on this thread, with this window as its owner.
        unsafe {
            let _ = CloseClipboard();
            let _ = DestroyWindow(self.0);
        }
    }
}

/// Puts `s` on the clipboard as Unicode text, replacing what is there.
pub fn set_text(s: &str) -> Result<(), String> {
    let units: Vec<u16> = s.encode_utf16().chain(Some(0)).collect();
    let bytes = units.len() * 2;
    let _open = Open::new()?;
    let fail = |what: &str| format!("Could not copy to the clipboard ({what}).");
    // SAFETY: the buffer is `bytes` long, locked while it is written, and handed to the clipboard, which owns it after a
    // successful `SetClipboardData`; on failure it is freed here.
    unsafe {
        // The memory is ready before the clipboard is emptied: a failed allocation leaves the old content in place.
        let mem = GlobalAlloc(GMEM_MOVEABLE, bytes).map_err(|_| fail("out of memory"))?;
        let ptr = GlobalLock(mem).cast::<u16>();
        if ptr.is_null() {
            let _ = GlobalFree(Some(mem));
            return Err(fail("memory"));
        }
        std::ptr::copy_nonoverlapping(units.as_ptr(), ptr, units.len());
        let _ = GlobalUnlock(mem);
        if EmptyClipboard().is_err() {
            let _ = GlobalFree(Some(mem));
            return Err(BUSY.to_string());
        }
        if SetClipboardData(CF_UNICODETEXT, Some(HANDLE(mem.0))).is_err() {
            let _ = GlobalFree(Some(mem));
            return Err(fail("refused"));
        }
    }
    Ok(())
}

/// The text on the clipboard, cut to `max_chars` characters. `None` when the clipboard holds no text, empty text, or is
/// busy.
pub fn get_text(max_chars: usize) -> Option<String> {
    let _open = Open::new().ok()?;
    // SAFETY: the handle belongs to the clipboard and is only read, locked, within its reported size.
    let units = unsafe {
        let handle = GetClipboardData(CF_UNICODETEXT).ok()?;
        let mem = HGLOBAL(handle.0);
        let ptr = GlobalLock(mem).cast::<u16>();
        if ptr.is_null() {
            return None;
        }
        // Two units per character is the most a character takes; the rest is never copied.
        let capacity = (GlobalSize(mem) / 2).min(max_chars.saturating_mul(2));
        let all = std::slice::from_raw_parts(ptr, capacity);
        let end = all.iter().position(|&u| u == 0).unwrap_or(all.len());
        let units = all[..end].to_vec();
        let _ = GlobalUnlock(mem);
        units
    };
    let text: String = String::from_utf16_lossy(&units)
        .chars()
        .take(max_chars)
        .collect();
    (!text.is_empty()).then_some(text)
}

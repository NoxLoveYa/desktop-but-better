//! Reading the current layout of the app the user types in (docs/status-items-extra.md 4.2).

use std::time::Instant;

use windows::core::BOOL;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::KeyboardAndMouse::GetKeyboardLayout;
use windows::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, GetGUIThreadInfo, GetWindowThreadProcessId, SystemParametersInfoW,
    GUITHREADINFO, SPI_GETTHREADLOCALINPUTSETTINGS, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
};

use crate::list::{self, Entry};
use crate::win;

/// What one read found. Window handles are stored as numbers so the value is `Send`.
pub struct Reading {
    pub fg: isize,
    pub fg_thread: u32,
    pub focus: isize,
    pub focus_thread: u32,
    /// The thread whose layout was read (`input_thread`).
    pub thread: u32,
    pub hkl: usize,
    /// The layout of the foreground window's own thread, to compare with `hkl` (K6).
    pub hkl_fg_thread: usize,
    pub micros: u128,
}

pub fn foreground() -> HWND {
    // SAFETY: plain call.
    unsafe { GetForegroundWindow() }
}

/// Docs 4.2 step 2: the focus window's thread when there is one, else the foreground window's.
pub fn input_thread(fg_thread: u32, focus_thread: u32) -> u32 {
    if focus_thread != 0 {
        focus_thread
    } else {
        fg_thread
    }
}

pub fn thread_of(hwnd: HWND) -> u32 {
    // SAFETY: plain call; an invalid window gives 0.
    unsafe { GetWindowThreadProcessId(hwnd, None) }
}

pub fn focus_of_thread(thread: u32) -> HWND {
    let mut gti = GUITHREADINFO {
        cbSize: size_of::<GUITHREADINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: `gti` has its size set and outlives the call.
    match unsafe { GetGUIThreadInfo(thread, &mut gti) } {
        Ok(()) => gti.hwndFocus,
        Err(_) => HWND::default(),
    }
}

pub fn read(fg: HWND) -> Option<Reading> {
    let t0 = Instant::now();
    let fg_thread = thread_of(fg);
    if fg_thread == 0 {
        return None;
    }
    let focus = focus_of_thread(fg_thread);
    let focus_thread = if focus.0.is_null() {
        0
    } else {
        thread_of(focus)
    };
    let thread = input_thread(fg_thread, focus_thread);
    // SAFETY: plain calls; a gone thread gives a null handle.
    let (hkl, hkl_fg_thread) = unsafe {
        (
            GetKeyboardLayout(thread).0 as usize,
            GetKeyboardLayout(fg_thread).0 as usize,
        )
    };
    Some(Reading {
        fg: fg.0 as isize,
        fg_thread,
        focus: focus.0 as isize,
        focus_thread,
        thread,
        hkl,
        hkl_fg_thread,
        micros: t0.elapsed().as_micros(),
    })
}

/// Docs 4.2 step 4: the same handle first, else the first entry with the same language id.
pub fn match_entry(entries: &[Entry], hkl: usize) -> Option<usize> {
    entries.iter().position(|e| e.hkl == hkl).or_else(|| {
        entries
            .iter()
            .position(|e| e.langid == (hkl & 0xFFFF) as u16)
    })
}

/// `SPI_GETTHREADLOCALINPUTSETTINGS`: `Some(true)` when each app window has its own input method.
pub fn per_window_mode() -> Option<bool> {
    let mut v = BOOL(0);
    // SAFETY: `v` outlives the call and is the BOOL this action writes.
    let r = unsafe {
        SystemParametersInfoW(
            SPI_GETTHREADLOCALINPUTSETTINGS,
            0,
            Some(&mut v as *mut BOOL as *mut _),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    r.ok().map(|()| v.as_bool())
}

pub fn describe(r: &Reading, entries: &[Entry]) -> String {
    let fg = HWND(r.fg as *mut _);
    let pid = win::pid_of(fg);
    let focus = HWND(r.focus as *mut _);
    let focus_class = if r.focus == 0 {
        "-".to_string()
    } else {
        win::class_of(focus)
    };
    let entry = match_entry(entries, r.hkl)
        .map(|i| format!("entry #{i} {}", list::short(&entries[i])))
        .unwrap_or_else(|| "no entry".into());
    format!(
        "fg {:#x} {} [{}, pid {pid}, {}] fg_thread {} focus {:#x} {focus_class} focus_thread {} | thread {} HKL {:#010x} ({}) | HKL(fg_thread) {:#010x} | {entry} | {} us",
        r.fg,
        win::class_of(fg),
        win::exe_of(pid),
        win::elevation_hint(pid),
        r.fg_thread,
        r.focus,
        r.focus_thread,
        r.thread,
        r.hkl,
        crate::names::code((r.hkl & 0xFFFF) as u16),
        r.hkl_fg_thread,
        r.micros
    )
}

/// Prints the reading of the current foreground window (the "read" half of every signal line).
pub fn print_foreground(entries: &[Entry], why: &str) {
    match read(foreground()) {
        Some(r) => say!("  read after {why}: {}", describe(&r, entries)),
        None => say!("  read after {why}: no foreground window"),
    }
}

#[cfg(test)]
mod tests;

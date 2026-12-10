//! Reading the layout of the app the user types in (`docs/status-items-extra.md` 4.2), and the system's own list of
//! handles (the fallback of 4.4).

use windows::core::BOOL;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyboardLayout, GetKeyboardLayoutList, HKL};
use windows::Win32::UI::WindowsAndMessaging::{
    GetGUIThreadInfo, GetWindowThreadProcessId, SystemParametersInfoW, GUITHREADINFO,
    SPI_GETTHREADLOCALINPUTSETTINGS, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
};

use super::{Entry, Hkl};

/// Step 2 of the reading: the thread of the focus window when there is one (a UWP frame's focus belongs to the app's
/// process, not the frame host's), else the foreground window's own thread.
pub fn input_thread(fg_thread: u32, focus_thread: u32) -> u32 {
    if focus_thread != 0 {
        focus_thread
    } else {
        fg_thread
    }
}

pub(super) fn thread_of(hwnd: HWND) -> u32 {
    // SAFETY: plain call; an invalid window gives 0.
    unsafe { GetWindowThreadProcessId(hwnd, None) }
}

/// The window with the keyboard focus in `thread`, null when there is none (or the thread is gone).
pub(super) fn focus_of_thread(thread: u32) -> HWND {
    let mut info = GUITHREADINFO {
        cbSize: size_of::<GUITHREADINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: `info` has its size set and outlives the call.
    match unsafe { GetGUIThreadInfo(thread, &mut info) } {
        Ok(()) => info.hwndFocus,
        Err(_) => HWND::default(),
    }
}

/// The layout handle of the app whose window is `fg` (the last foreground window that is not ours): its input thread's
/// `GetKeyboardLayout`. `None` when the window or its thread is gone (the caller keeps the last value). A few
/// microseconds; any thread may call it.
pub fn current(fg: HWND) -> Option<Hkl> {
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
    // SAFETY: plain call; a gone thread gives a null handle.
    let hkl = unsafe { GetKeyboardLayout(input_thread(fg_thread, focus_thread)) };
    (!hkl.0.is_null()).then_some(hkl.0 as Hkl)
}

/// Step 4 of the reading: the entry with the same handle, else the first entry with the same language id (an IME's TIP
/// shows its language's handle).
pub fn match_entry(entries: &[Entry], hkl: Hkl) -> Option<usize> {
    entries.iter().position(|e| e.hkl == hkl).or_else(|| {
        entries
            .iter()
            .position(|e| e.langid == (hkl & 0xFFFF) as u16)
    })
}

/// `Some(true)` when each app window keeps its own input method (`SPI_GETTHREADLOCALINPUTSETTINGS`), `Some(false)` when
/// one method is shared by every app, `None` when the system call fails.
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

/// The handles `GetKeyboardLayoutList` returns, in its order (layouts only: no TIPs).
pub fn installed() -> Vec<Hkl> {
    // SAFETY: the first call asks for the count, the second fills a slice of that size.
    unsafe {
        let n = GetKeyboardLayoutList(None);
        if n <= 0 {
            return Vec::new();
        }
        let mut v = vec![HKL::default(); n as usize];
        let got = GetKeyboardLayoutList(Some(&mut v)).max(0) as usize;
        v.truncate(got);
        v.into_iter().map(|h| h.0 as Hkl).collect()
    }
}

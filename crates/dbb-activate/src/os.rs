//! The Windows calls of the ladder ([`crate::ladder::Os`]). Every call is a plain call with a handle or an id by value;
//! `ShowWindowAsync` and `SetWindowPos(SWP_ASYNCWINDOWPOS)` only queue, so a hung window cannot stall the caller.

use windows::Win32::{
    Foundation::{GetLastError, SetLastError, HWND, WIN32_ERROR},
    System::Threading::{AttachThreadInput, GetCurrentProcessId, GetCurrentThreadId},
    UI::{
        Input::KeyboardAndMouse::{
            SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS,
            KEYEVENTF_KEYUP, VIRTUAL_KEY,
        },
        WindowsAndMessaging::{
            BringWindowToTop, GetForegroundWindow, GetWindowLongPtrW, GetWindowThreadProcessId,
            IsHungAppWindow, IsIconic, SetForegroundWindow, SetWindowPos, ShowWindowAsync,
            GWL_EXSTYLE, HWND_TOP, HWND_TOPMOST, SWP_ASYNCWINDOWPOS, SWP_NOACTIVATE, SWP_NOMOVE,
            SWP_NOOWNERZORDER, SWP_NOSIZE, SW_RESTORE, WS_EX_TOPMOST,
        },
    },
};

use crate::{
    inject::{InjectGuard, SEQUENCE},
    ladder::{Hwnd, Os},
};

fn hwnd(h: Hwnd) -> HWND {
    HWND(h as *mut _)
}

/// The ladder on the real system.
pub struct WinOs {
    entitled: Box<dyn Fn() -> bool + Send>,
}

impl WinOs {
    /// A ladder whose entitlement is never withdrawn (a popup of ours, the admin helper: dbb-shell judged it).
    pub fn new() -> Self {
        Self::entitled_while(|| true)
    }

    /// A ladder that asks `entitled` before every step beyond the plain call (dbb-shell: the user typed nothing since the
    /// click).
    pub fn entitled_while(entitled: impl Fn() -> bool + Send + 'static) -> Self {
        WinOs {
            entitled: Box::new(entitled),
        }
    }
}

impl Default for WinOs {
    fn default() -> Self {
        Self::new()
    }
}

/// `true` for `HWND_TOPMOST`: a topmost window stays topmost, a normal one never becomes topmost.
fn stays_topmost(ex_style: u32) -> bool {
    ex_style & WS_EX_TOPMOST.0 != 0
}

fn key(vk: u16, up: bool) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(vk),
                wScan: 0,
                dwFlags: if up {
                    KEYEVENTF_KEYUP
                } else {
                    KEYBD_EVENT_FLAGS(0)
                },
                time: 0,
                // Untagged on purpose: it looks like a typed Alt and Ctrl tap.
                dwExtraInfo: 0,
            },
        },
    }
}

impl Os for WinOs {
    fn foreground(&mut self) -> Hwnd {
        // SAFETY: a plain call.
        unsafe { GetForegroundWindow() }.0 as isize
    }

    fn describe(&mut self, w: Hwnd) -> String {
        if w == 0 {
            return "none".into();
        }
        let mut pid = 0u32;
        // SAFETY: `pid` is a live local the call writes through; a stale handle leaves it 0.
        unsafe { GetWindowThreadProcessId(hwnd(w), Some(&mut pid)) };
        // SAFETY: a plain call.
        let ours = pid == unsafe { GetCurrentProcessId() };
        format!("{w:#x} pid {pid} ({})", if ours { "ours" } else { "other" })
    }

    fn current_thread(&mut self) -> u32 {
        // SAFETY: a plain call.
        unsafe { GetCurrentThreadId() }
    }

    fn thread_of(&mut self, w: Hwnd) -> u32 {
        if w == 0 {
            return 0;
        }
        // SAFETY: a plain call.
        unsafe { GetWindowThreadProcessId(hwnd(w), None) }
    }

    fn hung(&mut self, w: Hwnd) -> bool {
        // SAFETY: a plain call that does not wait on the window.
        w != 0 && unsafe { IsHungAppWindow(hwnd(w)) }.as_bool()
    }

    fn minimized(&mut self, w: Hwnd) -> bool {
        // SAFETY: a plain call; a stale handle answers false.
        unsafe { IsIconic(hwnd(w)) }.as_bool()
    }

    fn restore(&mut self, w: Hwnd) -> bool {
        // SAFETY: posts to the window's thread and returns at once; it does not wait for a hung window.
        unsafe { ShowWindowAsync(hwnd(w), SW_RESTORE) }.as_bool()
    }

    fn set_foreground(&mut self, w: Hwnd) -> Result<(), u32> {
        // SAFETY: plain calls with a handle by value (ours, or another app's: a stale handle fails).
        let error = unsafe {
            SetLastError(WIN32_ERROR(0));
            let _ = SetForegroundWindow(hwnd(w));
            GetLastError().0
        };
        // `SetForegroundWindow` reports success for some refusals: the foreground window is what counts.
        if self.foreground() == w {
            Ok(())
        } else {
            Err(error)
        }
    }

    fn attach(&mut self, other: u32) -> bool {
        // SAFETY: a plain call; the caller detaches again ([`crate::ladder`]'s guard).
        unsafe { AttachThreadInput(GetCurrentThreadId(), other, true) }.as_bool()
    }

    fn detach(&mut self, other: u32) -> bool {
        // SAFETY: a plain call.
        unsafe { AttachThreadInput(GetCurrentThreadId(), other, false) }.as_bool()
    }

    fn to_top(&mut self, w: Hwnd) {
        // SAFETY: a plain call with a handle by value.
        let _ = unsafe { BringWindowToTop(hwnd(w)) };
    }

    fn inject(&mut self) -> bool {
        let inputs = SEQUENCE.map(|(vk, up)| key(vk, up));
        // Marks the events as ours for a keyboard hook of this process while `SendInput` runs them through it.
        let _own = InjectGuard::new();
        // SAFETY: `inputs` is a live array and the size is that of one `INPUT`.
        let sent = unsafe { SendInput(&inputs, size_of::<INPUT>() as i32) };
        sent as usize == inputs.len()
    }

    fn raise_top(&mut self, w: Hwnd) -> bool {
        let w = hwnd(w);
        // SAFETY: a plain read on a handle that may be stale (it then answers 0).
        let ex_style = unsafe { GetWindowLongPtrW(w, GWL_EXSTYLE) } as u32;
        let after = if stays_topmost(ex_style) {
            HWND_TOPMOST
        } else {
            HWND_TOP
        };
        // SAFETY: an asynchronous call on a handle that may be stale (it fails then); no move, no resize, no activation,
        // and the window's owner-ownee order is left alone.
        unsafe {
            SetWindowPos(
                w,
                Some(after),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_ASYNCWINDOWPOS,
            )
        }
        .is_ok()
    }

    fn entitled(&mut self) -> bool {
        (self.entitled)()
    }

    fn pause(&mut self) {
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
}

#[cfg(test)]
mod tests;

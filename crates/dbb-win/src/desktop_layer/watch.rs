//! The wake source for "the desktop layer may look different": a hidden top-level window on a thread of its own that
//! sleeps in `GetMessage`. Top-level windows get the broadcasts a message-only window does not: `WM_SETTINGCHANGE` with
//! `SPI_SETDESKWALLPAPER` (also sent for each step of a slideshow, and by programs that set the wallpaper through the
//! system) and `WM_DISPLAYCHANGE` (resolution, monitors). Nothing runs between messages: no timer, no polling.
//!
//! A wallpaper program that only repaints its own window sends neither; the caller's snapshot on page open covers that.

use windows::{
    core::PCWSTR,
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, WPARAM},
        System::{LibraryLoader::GetModuleHandleW, Threading::GetCurrentThreadId},
        UI::WindowsAndMessaging::{
            CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW,
            GetWindowLongPtrW, PostThreadMessageW, RegisterClassExW, SetWindowLongPtrW,
            TranslateMessage, GWLP_USERDATA, MSG, WM_DISPLAYCHANGE, WM_QUIT, WM_SETTINGCHANGE,
            WNDCLASSEXW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP,
        },
    },
};

/// `SPI_SETDESKWALLPAPER`.
const SPI_SETDESKWALLPAPER: usize = 0x14;

/// What changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    /// The wallpaper was set (`SPI_SETDESKWALLPAPER`).
    Wallpaper,
    /// The display configuration changed (`WM_DISPLAYCHANGE`).
    Display,
}

/// Which change a message is, if any.
pub fn classify(msg: u32, wparam: usize) -> Option<Change> {
    match msg {
        WM_SETTINGCHANGE if wparam == SPI_SETDESKWALLPAPER => Some(Change::Wallpaper),
        WM_DISPLAYCHANGE => Some(Change::Display),
        _ => None,
    }
}

type Callback = Box<dyn Fn(Change) + Send>;

/// The watching thread. Dropping it ends the thread.
pub struct Watcher {
    thread_id: u32,
    join: Option<std::thread::JoinHandle<()>>,
}

impl Drop for Watcher {
    fn drop(&mut self) {
        // SAFETY: a plain call; a thread that is already gone makes it fail.
        let _ = unsafe { PostThreadMessageW(self.thread_id, WM_QUIT, WPARAM(0), LPARAM(0)) };
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if let Some(change) = classify(msg, wparam.0) {
        // SAFETY: the user data is the `Callback` box `spawn` stored, valid until the window is destroyed.
        let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const Callback;
        if !ptr.is_null() {
            // SAFETY: as above.
            unsafe { (*ptr)(change) };
        }
    }
    // SAFETY: forwarding the message this procedure was called with.
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

/// Starts the watching thread. `on_change` runs on it: send an event to your loop and return.
pub fn spawn(on_change: impl Fn(Change) + Send + 'static) -> Result<Watcher, String> {
    let (tx, rx) = std::sync::mpsc::channel::<Result<u32, String>>();
    let join = std::thread::Builder::new()
        .name("desktop-watch".into())
        .spawn(move || run(Box::new(on_change), tx))
        .map_err(|e| format!("desktop watch thread: {e}"))?;
    match rx.recv() {
        Ok(Ok(thread_id)) => Ok(Watcher {
            thread_id,
            join: Some(join),
        }),
        Ok(Err(e)) => Err(e),
        Err(_) => Err("desktop watch thread ended at once".into()),
    }
}

fn run(callback: Callback, ready: std::sync::mpsc::Sender<Result<u32, String>>) {
    let name: Vec<u16> = "dbb-desktop-watch"
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    // SAFETY: plain calls; `name` outlives them. Registering twice fails with "class exists": harmless.
    let created = unsafe {
        let instance = GetModuleHandleW(None).map_err(|e| format!("GetModuleHandleW: {e}"));
        instance.and_then(|instance| {
            let class = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(window_proc),
                hInstance: instance.into(),
                lpszClassName: PCWSTR(name.as_ptr()),
                ..Default::default()
            };
            RegisterClassExW(&class);
            CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                PCWSTR(name.as_ptr()),
                PCWSTR(name.as_ptr()),
                WS_POPUP,
                0,
                0,
                0,
                0,
                None,
                None,
                Some(instance.into()),
                None,
            )
            .map_err(|e| format!("CreateWindowExW: {e}"))
        })
    };
    let hwnd = match created {
        Ok(h) => h,
        Err(e) => {
            let _ = ready.send(Err(e));
            return;
        }
    };
    let callback = Box::new(callback);
    let raw = Box::into_raw(callback);
    // SAFETY: the box is freed after the window is destroyed, below.
    unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, raw as isize) };
    // SAFETY: a plain call.
    let _ = ready.send(Ok(unsafe { GetCurrentThreadId() }));
    let mut msg = MSG::default();
    // SAFETY: the loop of this thread's one window; `GetMessageW` sleeps until a message comes.
    unsafe {
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        let _ = DestroyWindow(hwnd);
        drop(Box::from_raw(raw));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_wallpaper_setting_and_display_changes_count() {
        assert_eq!(classify(WM_SETTINGCHANGE, 0x14), Some(Change::Wallpaper));
        assert_eq!(classify(WM_SETTINGCHANGE, 0x2A), None);
        assert_eq!(classify(WM_DISPLAYCHANGE, 32), Some(Change::Display));
        assert_eq!(classify(0x0001, 0x14), None);
    }

    #[test]
    fn the_watcher_starts_and_stops() {
        let w = spawn(|_| {}).expect("a watcher");
        drop(w);
    }
}

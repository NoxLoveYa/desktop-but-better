//! Switching the app the user came from (`docs/status-items-extra.md` 4.5).

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    ActivateKeyboardLayout, ACTIVATE_KEYBOARD_LAYOUT_FLAGS, HKL,
};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_INPUTLANGCHANGEREQUEST};

use super::read::{focus_of_thread, installed, thread_of};
use super::watch::Job;
use super::{send, Entry, Hkl, Kind};

/// How a pick is applied.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Method {
    /// A: `WM_INPUTLANGCHANGEREQUEST` posted to the focus window of the target; the app accepts it. In global mode the
    /// layout becomes every app's.
    Post,
    /// B: `ITfInputProcessorProfileMgr::ActivateProfile` for the whole session, on the keyboard thread. It cannot
    /// target one window.
    Tsf,
    /// `ActivateKeyboardLayout` on the calling thread, for a target that is our own window.
    Local,
}

/// The method of a first try. A layout uses A (the app decides). A TIP uses B in global mode, and A with its
/// language's handle in per-window mode (B cannot target one window). A target of ours takes the layout on the
/// calling thread.
pub fn choose(kind: Kind, per_window: bool, ours: bool) -> Method {
    match (kind, per_window, ours) {
        (Kind::Layout, _, true) => Method::Local,
        (Kind::Layout, _, false) => Method::Post,
        (Kind::Tip, false, _) => Method::Tsf,
        (Kind::Tip, true, _) => Method::Post,
    }
}

/// What to try once when the re-read after a pick shows no change: only a post to an elevated window in global mode
/// (UIPI may have dropped it) is tried again, by B. In per-window mode, and for everything else, nothing more.
pub fn retry(first: Method, per_window: bool, elevated: bool) -> Option<Method> {
    (first == Method::Post && elevated && !per_window).then_some(Method::Tsf)
}

/// The handle to post: the entry's own, else the first installed handle of its language.
pub fn hkl_for(entry: &Entry, installed: &[Hkl]) -> Option<Hkl> {
    (entry.hkl != 0).then_some(entry.hkl).or_else(|| {
        installed
            .iter()
            .copied()
            .find(|h| (h & 0xFFFF) as u16 == entry.langid)
    })
}

/// Applies `entry` with `method`. `target` is the window the user came from (the foreground one at the click). A
/// success means the request was handed over, not that the app took it: the caller reads the layout again at 60 and
/// 250 ms. `Method::Tsf` is queued to the keyboard thread and fails when that thread does not run.
pub fn apply(target: HWND, entry: &Entry, method: Method) -> Result<(), String> {
    match method {
        Method::Tsf => send(Job::Activate(Box::new(entry.clone())))
            .then_some(())
            .ok_or_else(|| "the keyboard thread does not run".to_string()),
        Method::Post => {
            let hkl = hkl_for(entry, &installed()).ok_or("the entry has no layout handle")?;
            let focus = focus_of_thread(thread_of(target));
            let window = if focus.0.is_null() { target } else { focus };
            // SAFETY: a plain post; a failure is reported to the caller.
            unsafe {
                PostMessageW(
                    Some(window),
                    WM_INPUTLANGCHANGEREQUEST,
                    WPARAM(0),
                    LPARAM(hkl as isize),
                )
            }
            .map_err(|e| format!("PostMessageW: {e}"))
        }
        Method::Local => {
            let hkl = hkl_for(entry, &installed()).ok_or("the entry has no layout handle")?;
            // SAFETY: a plain call; it changes this thread's layout.
            unsafe { ActivateKeyboardLayout(HKL(hkl as *mut _), ACTIVATE_KEYBOARD_LAYOUT_FLAGS(0)) }
                .map(|_| ())
                .map_err(|e| format!("ActivateKeyboardLayout: {e}"))
        }
    }
}

//! The popup mode of a `GlassWindow` (docs/shell-design.md 4.1 "Menu, popover", W11): the same two windows and the same
//! composition trees as a bar, except that the **input window can take the foreground**. The visible window stays
//! click-through and never activates; the input window (shaped like the glass by `set_input`) receives the mouse and,
//! when it is `activatable`, the keyboard focus. A popup that opens a cascade (a submenu) makes the first window
//! activatable and the others not, so the keyboard stays with the first.
//!
//! The window procedure of the input window belongs to the caller (`popup::Host`): it gets mouse, keyboard and
//! activation messages, which the bar's input window ignores.

use dbb_win::{backdrop::Rect, comp::{CompHost, REQUIRED_EX_STYLE}};
use windows::{
    core::{w, PCWSTR},
    Win32::{
        Foundation::HWND,
        UI::WindowsAndMessaging::{
            DestroyWindow, SetForegroundWindow, SetLayeredWindowAttributes, ShowWindow, LWA_ALPHA, SW_HIDE, SW_SHOW,
            SW_SHOWNOACTIVATE, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT,
        },
    },
};

use super::{
    native::{self, default_proc, Pair, WndProc},
    GlassWindow,
};

/// The class of the visible window of every popup: composition only, never activates.
const CLASS_POPUP: PCWSTR = w!("DesktopButBetter.Popup");

/// How a popup's windows are made.
#[derive(Clone, Copy)]
pub struct PopupSpec {
    /// The class of the input window (registered with `input_proc` on first use).
    pub input_class: PCWSTR,
    /// Window procedure of the input window: mouse, keyboard, activation and timer messages arrive here. Like every
    /// procedure of the shell it must not touch the app state (see `msgs`).
    pub input_proc: WndProc,
    /// The input window may take the foreground (`WS_EX_NOACTIVATE` is left off). A cascade's later windows are not.
    pub activatable: bool,
}

fn create_pair(spec: &PopupSpec, rect: Rect) -> Result<Pair, String> {
    native::register(CLASS_POPUP, default_proc);
    native::register(spec.input_class, spec.input_proc);
    let base = REQUIRED_EX_STYLE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST;
    let visible = native::create(CLASS_POPUP, base | WS_EX_NOACTIVATE | WS_EX_LAYERED | WS_EX_TRANSPARENT, rect)?;
    // SAFETY: our window; the layered window needs its alpha set before it is shown.
    if let Err(e) = unsafe { SetLayeredWindowAttributes(visible, Default::default(), 255, LWA_ALPHA) } {
        // SAFETY: the window was made above and is destroyed once.
        let _ = unsafe { DestroyWindow(visible) };
        return Err(format!("SetLayeredWindowAttributes: {e}"));
    }
    let input_ex = if spec.activatable { base } else { base | WS_EX_NOACTIVATE };
    match native::create(spec.input_class, input_ex, rect) {
        Ok(input) => Ok(Pair { visible, input }),
        Err(e) => {
            // SAFETY: as above.
            let _ = unsafe { DestroyWindow(visible) };
            Err(e)
        }
    }
}

impl GlassWindow {
    /// Makes a hidden popup pair at `rect`. Everything else (look, glass, content, `draw`) is as for a bar window.
    pub fn new_popup(host: &CompHost, spec: &PopupSpec, rect: Rect) -> Result<Self, String> {
        let pair = create_pair(spec, rect)?;
        Self::from_pair(host, pair, rect)
    }

    /// The input window: what takes the mouse and the keyboard focus.
    pub fn input_hwnd(&self) -> isize {
        self.pair.input.0 as isize
    }

    /// Shows the popup above the bars. The visible window never activates; the input window does when `activate`
    /// (and is then made the foreground window: allowed, the user's click was the last input our process got).
    pub fn show_popup(&mut self, activate: bool) {
        // Above bars that re-asserted their own z-order since this window was made.
        self.pair.set_topmost(true);
        self.topmost = true;
        // SAFETY: our windows; the visible one never activates, the input one only when asked.
        unsafe {
            let _ = ShowWindow(self.pair.visible, SW_SHOWNOACTIVATE);
            let _ = ShowWindow(self.pair.input, if activate { SW_SHOW } else { SW_SHOWNOACTIVATE });
            if activate {
                let _ = SetForegroundWindow(HWND(self.pair.input.0));
            }
        }
        self.shown = true;
    }

    /// Takes the popup off the screen (a cascade's window that is not needed now). It can be shown again.
    pub fn hide_popup(&mut self) {
        // SAFETY: our windows.
        unsafe {
            let _ = ShowWindow(self.pair.input, SW_HIDE);
            let _ = ShowWindow(self.pair.visible, SW_HIDE);
        }
        self.shown = false;
    }
}

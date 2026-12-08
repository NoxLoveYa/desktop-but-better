//! The popup mode of a `GlassWindow` (docs/shell-design.md 4.1 "Menu, popover", W11): the same two windows and the same
//! composition trees as a bar, except that the **input window can take the foreground**. The visible window stays
//! click-through and never activates; the input window (shaped like the glass by `set_input`) receives the mouse and,
//! when it is `activatable`, the keyboard focus. A popup that opens a cascade (a submenu) makes the first window
//! activatable and the others not, so the keyboard stays with the first.
//!
//! The window procedure of the input window belongs to the caller (`popup::Host`): it gets mouse, keyboard and
//! activation messages, which the bar's input window ignores.

use dbb_activate::{ladder, Req, Way, WinOs};
use dbb_win::{
    backdrop::Rect,
    comp::{CompHost, REQUIRED_EX_STYLE},
};
use windows::{
    core::{w, PCWSTR},
    Win32::{
        Foundation::HWND,
        UI::{
            Input::KeyboardAndMouse::SetFocus,
            WindowsAndMessaging::{
                DestroyWindow, GetWindowLongPtrW, SetLayeredWindowAttributes, SetWindowLongPtrW,
                ShowWindow, GWL_EXSTYLE, LWA_ALPHA, SW_HIDE, SW_SHOWNOACTIVATE, WS_EX_LAYERED,
                WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT,
            },
        },
    },
};

use super::{
    native::{self, default_proc, Pair, WndProc},
    GlassWindow,
};
use crate::apps::focus;

/// Makes `h` (one of our visible, activatable windows) the foreground window and gives it the keyboard focus.
///
/// Windows only lets a process take the foreground when it received the last input event (the user's click on one
/// of our bars is that event), or when it already is the foreground process; any other call is turned into a flashing
/// taskbar button. The steps are those of the activation ladder (`dbb-activate`, docs/window-switching.md 2.5): the
/// plain call, made at once, then the injected Alt tap. This runs on the UI thread (the popup needs the answer and the
/// keyboard focus now), so it waits for nothing: each step is checked once, without the pauses of the activations of
/// other apps' windows, and it never attaches to the foreground window's thread (a front window stuck in a call would
/// stall the UI thread, and the attach cannot be bounded; the ladder joins only the target's own thread here, when no
/// other program is in front). The result is checked with `GetForegroundWindow`, because `SetForegroundWindow`
/// reports success for some refusals. Like every activation it stops beyond the plain call when the user typed since it
/// began, or a newer activation took over.
pub fn take_foreground(h: HWND) -> Way {
    let req = Req {
        hwnd: h.0 as isize,
        restore: true,
        foreground_to: h.0 as isize,
        plain: true,
        entitled: true,
        z_order: false,
        waits: 0,
    };
    let guard = focus::activation_guard(focus::tick_now());
    let report = ladder::run(&mut WinOs::entitled_while(guard), &req);
    if report.way.took_foreground() {
        // SAFETY: a plain call on our own window, which is now the active one.
        unsafe {
            let _ = SetFocus(Some(h));
        }
    }
    log::debug!("popup foreground: {:?}: {}", report.way, report.describe());
    report.way
}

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
    let visible = native::create(
        CLASS_POPUP,
        base | WS_EX_NOACTIVATE | WS_EX_LAYERED | WS_EX_TRANSPARENT,
        rect,
    )?;
    // SAFETY: our window; the layered window needs its alpha set before it is shown.
    if let Err(e) =
        unsafe { SetLayeredWindowAttributes(visible, Default::default(), 255, LWA_ALPHA) }
    {
        // SAFETY: the window was made above and is destroyed once.
        let _ = unsafe { DestroyWindow(visible) };
        return Err(format!("SetLayeredWindowAttributes: {e}"));
    }
    let input_ex = if spec.activatable {
        base
    } else {
        base | WS_EX_NOACTIVATE
    };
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
        let mut window = Self::from_pair(host, pair, rect)?;
        // Not on the screen yet: no refraction source until `show_popup` (a level of a cascade that never opens makes none).
        window.set_refraction_hidden(true);
        window.set_popup_source();
        Ok(window)
    }

    /// The input window: what takes the mouse and the keyboard focus.
    pub fn input_hwnd(&self) -> isize {
        self.pair.input.0 as isize
    }

    /// Shows the popup above the bars. The visible window never activates; the input window becomes the foreground
    /// window when `activate` (the keyboard goes to it), by [`take_foreground`]. Returns `false` when the foreground
    /// could not be taken.
    ///
    /// The input window is shown without activation first, and the foreground is asked for explicitly after it is
    /// on screen: `ShowWindow(SW_SHOW)` makes its own, silent activation attempt under the same foreground-lock rules,
    /// and a window that is not yet visible cannot take the foreground at all.
    pub fn show_popup(&mut self, activate: bool) -> bool {
        // Above bars that re-asserted their own z-order since this window was made.
        self.pair.set_topmost(true);
        self.topmost = true;
        // SAFETY: our windows; neither is activated by the show.
        unsafe {
            let _ = ShowWindow(self.pair.visible, SW_SHOWNOACTIVATE);
            let _ = ShowWindow(self.pair.input, SW_SHOWNOACTIVATE);
        }
        self.shown = true;
        // Option B shows at once. Refraction (when asked for) starts now, or resumes for a level shown again, and takes
        // over at its first frame: the popup never waits for it. A suspended mirror is stacked under the glass again first.
        self.raise_source();
        self.set_refraction_hidden(false);
        !activate || take_foreground(self.pair.input).took_foreground()
    }

    /// Lets the input window take the foreground (`true`) or never (`false`: `WS_EX_NOACTIVATE`, clicks work through
    /// `MA_NOACTIVATE`). A pinned popover is not activatable until the user clicks it.
    pub fn set_activatable(&mut self, on: bool) {
        // SAFETY: our window; only the one style bit changes (the extended style is read and written back whole).
        unsafe {
            let ex = GetWindowLongPtrW(self.pair.input, GWL_EXSTYLE);
            let ex = if on {
                ex & !(WS_EX_NOACTIVATE.0 as isize)
            } else {
                ex | WS_EX_NOACTIVATE.0 as isize
            };
            SetWindowLongPtrW(self.pair.input, GWL_EXSTYLE, ex);
        }
    }

    /// Takes the foreground and the keyboard focus for the input window (after a click on it). `false` when refused.
    pub fn activate(&mut self) -> bool {
        let taken = take_foreground(self.pair.input).took_foreground();
        // Activation raises the window within the topmost band: the mirror stacks itself under the glass again, and the
        // tracker lists what is below it anew.
        self.raise_source();
        taken
    }

    /// Takes the popup off the screen (a cascade's window that is not needed now). It can be shown again.
    pub fn hide_popup(&mut self) {
        // SAFETY: our windows.
        unsafe {
            let _ = ShowWindow(self.pair.input, SW_HIDE);
            let _ = ShowWindow(self.pair.visible, SW_HIDE);
        }
        self.shown = false;
        // A parked window never carries a scheme hold to the next popup (start-launcher.md §8.2.2; no test reaches this
        // line without real windows, so keep it).
        self.hold_scheme(false);
        // Off the screen: a running source is suspended (it is stopped when the window is dropped).
        self.set_refraction_hidden(true);
    }
}

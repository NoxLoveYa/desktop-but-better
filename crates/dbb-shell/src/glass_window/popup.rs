//! The popup mode of a `GlassWindow` (docs/shell-design.md 4.1 "Menu, popover", W11): the same two windows and the same
//! composition trees as a bar, except that the **input window can take the foreground**. The visible window stays
//! click-through and never activates; the input window (shaped like the glass by `set_input`) receives the mouse and,
//! when it is `activatable`, the keyboard focus. A popup that opens a cascade (a submenu) makes the first window
//! activatable and the others not, so the keyboard stays with the first.
//!
//! The window procedure of the input window belongs to the caller (`popup::Host`): it gets mouse, keyboard and
//! activation messages, which the bar's input window ignores.

use dbb_win::{
    backdrop::Rect,
    comp::{CompHost, REQUIRED_EX_STYLE},
};
use windows::{
    core::{w, PCWSTR},
    Win32::{
        Foundation::HWND,
        System::Threading::{AttachThreadInput, GetCurrentThreadId},
        UI::{
            Input::KeyboardAndMouse::SetFocus,
            WindowsAndMessaging::{
                BringWindowToTop, DestroyWindow, GetForegroundWindow, GetWindowLongPtrW,
                GetWindowThreadProcessId, IsHungAppWindow, SetForegroundWindow,
                SetLayeredWindowAttributes, SetWindowLongPtrW, ShowWindow, GWL_EXSTYLE, LWA_ALPHA,
                SW_HIDE, SW_SHOWNOACTIVATE, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
                WS_EX_TOPMOST, WS_EX_TRANSPARENT,
            },
        },
    },
};

use super::{
    native::{self, default_proc, Pair, WndProc},
    GlassWindow,
};

/// How [`take_foreground`] got the foreground.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Way {
    /// `SetForegroundWindow` was enough: our process had the last input.
    Plain,
    /// It needed our thread to share the input state of the foreground thread for the call.
    Attached,
    /// Neither worked: the keyboard will not reach the window.
    Failed,
}

/// `true` when the call has to be made from the foreground thread's input state: there is another thread in front.
fn needs_attach(foreground_thread: u32, our_thread: u32) -> bool {
    foreground_thread != 0 && foreground_thread != our_thread
}

fn is_foreground(h: HWND) -> bool {
    // SAFETY: a plain call.
    let front = unsafe { GetForegroundWindow() };
    front == h
}

fn set_foreground(h: HWND) -> bool {
    // SAFETY: a plain call with a handle by value (ours, or another app's: a stale handle fails).
    unsafe {
        let _ = SetForegroundWindow(h);
    }
    is_foreground(h)
}

/// Makes `h` (one of our visible, activatable windows) the foreground window and gives it the keyboard focus.
///
/// Windows only lets a process take the foreground when it received the last input event (the user's click on one
/// of our bars is that event), or when it already is the foreground process; any other call is turned into a flashing
/// taskbar button. 1. The plain call, made at once, while the click is still the last input. 2. When that is refused
/// (another process got input in between, or the foreground lock is held), the last resort documented for the
/// restriction: join the input state of the foreground thread with `AttachThreadInput` for the length of one
/// `SetForegroundWindow` call, so that the system sees the request from the thread that owns the foreground.
/// The result is checked with `GetForegroundWindow`, because `SetForegroundWindow` reports success for some refusals.
pub fn take_foreground(h: HWND) -> Way {
    let way = acquire(h, true);
    if way != Way::Failed {
        // SAFETY: a plain call on our own window, which is now the active one.
        unsafe {
            let _ = SetFocus(Some(h));
        }
    }
    log::debug!("popup foreground: {way:?}");
    way
}

/// Brings `h`, a window of **another app** (a launched app's new window), to the front. As [`take_foreground`] but
/// without the keyboard focus, which only the window's own thread may set. `attach`: the fallback may borrow the
/// foreground thread's input state; the caller passes `false` when the user has given input elsewhere since the click
/// that entitles us (Windows then flashes the taskbar button instead of pulling the app in front of what they type in).
pub fn raise_foreground(h: HWND, attach: bool) -> Way {
    let way = acquire(h, attach);
    log::debug!(
        "app window {:#x} to the front: {way:?} (attach allowed: {attach})",
        h.0 as isize
    );
    way
}

fn acquire(h: HWND, attach: bool) -> Way {
    if set_foreground(h) {
        Way::Plain
    } else if attach {
        attach_and_set(h)
    } else {
        Way::Failed
    }
}

fn attach_and_set(h: HWND) -> Way {
    // SAFETY: plain calls; the attachment is undone before returning, whatever the result.
    unsafe {
        let ours = GetCurrentThreadId();
        let front = GetForegroundWindow();
        // A hung foreground window never reads its input queue: attaching to its thread would stall ours with it.
        if !front.0.is_null() && IsHungAppWindow(front).as_bool() {
            return Way::Failed;
        }
        // The same for the window to raise (a launched app that is still starting): the raise would wait on its thread.
        if IsHungAppWindow(h).as_bool() {
            return Way::Failed;
        }
        let theirs = if front.0.is_null() {
            0
        } else {
            GetWindowThreadProcessId(front, None)
        };
        if !needs_attach(theirs, ours) || !AttachThreadInput(ours, theirs, true).as_bool() {
            return Way::Failed;
        }
        let _ = BringWindowToTop(h);
        let taken = set_foreground(h);
        let _ = AttachThreadInput(ours, theirs, false);
        if taken {
            Way::Attached
        } else {
            Way::Failed
        }
    }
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
        !activate || take_foreground(self.pair.input) != Way::Failed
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
        let taken = take_foreground(self.pair.input) != Way::Failed;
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
        // Off the screen: a running source is suspended (it is stopped when the window is dropped).
        self.set_refraction_hidden(true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attaching_needs_another_thread_in_front() {
        assert!(needs_attach(7, 3), "another program's thread is in front");
        assert!(
            !needs_attach(3, 3),
            "our own thread is in front: nothing to join"
        );
        assert!(!needs_attach(0, 3), "no foreground window: nothing to join");
    }
}

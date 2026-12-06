//! The window message hook of the glass window (`docs/settings-glass.md` 4.4): a window subclass that forwards the
//! messages the capture source of the refraction mode needs as [`WindowMsg`]s, after the window has handled them, and never
//! consumes one.
//!
//! winit's message hook only sees posted messages, so it cannot see these. The subclass is installed over the window's
//! own procedure (and over the shadow subclass of `shadow_win.rs`, which is attached first). The previous procedure and
//! the sender are window properties: `GWLP_USERDATA` is winit's and `SetWindowSubclass` needs a comctl32 manifest this exe
//! does not have, the same reasons `shadow_win.rs` gives. Option B uses the messages only to keep [`Facts`](super::facts);
//! P5 acts on them.

use std::ffi::c_void;

use windows::{
    core::{w, PCWSTR},
    Win32::{
        Foundation::{HANDLE, HWND, LPARAM, LRESULT, WPARAM},
        UI::WindowsAndMessaging::{
            CallWindowProcW, GetPropW, GetWindowLongPtrW, RemovePropW, SetPropW, SetWindowLongPtrW,
            GWLP_WNDPROC, SIZE_MINIMIZED, SWP_NOZORDER, WINDOWPOS, WM_ENTERSIZEMOVE,
            WM_EXITSIZEMOVE, WM_NCDESTROY, WM_POWERBROADCAST, WM_SETTINGCHANGE, WM_SHOWWINDOW,
            WM_SIZE, WM_WINDOWPOSCHANGED, WNDPROC,
        },
    },
};

use super::facts::WindowMsg;

/// The window procedure the window had before the subclass, and the sender: both are window properties.
const PROP_PROC: PCWSTR = w!("DesktopButBetter.Settings.Hook.Proc");
const PROP_SEND: PCWSTR = w!("DesktopButBetter.Settings.Hook.Send");

type Send = Box<dyn Fn(WindowMsg)>;

/// The message `msg` as a [`WindowMsg`], when it is one the glass window forwards. `pos_flags` reads the flags of the
/// `WINDOWPOS` of a `WM_WINDOWPOSCHANGED`, only when that message is the one decoded.
pub fn decode(msg: u32, wparam: usize, pos_flags: impl FnOnce() -> u32) -> Option<WindowMsg> {
    match msg {
        WM_ENTERSIZEMOVE => Some(WindowMsg::EnterSizeMove),
        WM_EXITSIZEMOVE => Some(WindowMsg::ExitSizeMove),
        // SIZE_RESTORED, SIZE_MAXIMIZED and SIZE_MINIMIZED; the two "max" show and hide codes are about pop-ups.
        WM_SIZE => match wparam as u32 {
            SIZE_MINIMIZED => Some(WindowMsg::Minimised(true)),
            0 | 2 => Some(WindowMsg::Minimised(false)),
            _ => None,
        },
        WM_SHOWWINDOW => Some(WindowMsg::Shown(wparam != 0)),
        WM_WINDOWPOSCHANGED => (pos_flags() & SWP_NOZORDER.0 == 0).then_some(WindowMsg::ZOrder),
        WM_SETTINGCHANGE => Some(WindowMsg::SettingChange),
        WM_POWERBROADCAST => Some(WindowMsg::Power),
        _ => None,
    }
}

/// The subclass procedure: the window handles the message first, then it is forwarded.
unsafe extern "system" fn subclass_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // SAFETY: the property is set by `attach` before this procedure is installed and removed after it is.
    let old = unsafe { GetPropW(hwnd, PROP_PROC) };
    // SAFETY: `old` is the procedure `GetWindowLongPtrW` returned, called with the message as received.
    let result = unsafe {
        let proc: WNDPROC = std::mem::transmute::<*mut c_void, WNDPROC>(old.0);
        CallWindowProcW(proc, hwnd, msg, wparam, lparam)
    };
    let pos_flags = || {
        // SAFETY: for `WM_WINDOWPOSCHANGED`, `lparam` points to the message's `WINDOWPOS`, valid during the call.
        unsafe { (*(lparam.0 as *const WINDOWPOS)).flags.0 }
    };
    if let Some(decoded) = decode(msg, wparam.0, pos_flags) {
        // The sender is looked up after the call: the window's own handling may have dropped the hook.
        // SAFETY: a non-null `PROP_SEND` is the `Box<Send>` of `attach`, alive while the property is set, and used on this
        // thread only, outside any other borrow of it.
        unsafe {
            let send = GetPropW(hwnd, PROP_SEND);
            if !send.0.is_null() {
                (*send.0.cast::<Send>())(decoded);
            }
        }
    }
    if msg == WM_NCDESTROY {
        // SAFETY: the window is gone: the sender is ours to free, once (`Drop` finds the property removed).
        unsafe {
            let _ = RemovePropW(hwnd, PROP_PROC);
            if let Ok(send) = RemovePropW(hwnd, PROP_SEND) {
                drop(Box::from_raw(send.0.cast::<Send>()));
            }
        }
    }
    result
}

/// The subclass of one window. Dropping it takes the subclass off.
pub struct Hooks {
    hwnd: HWND,
}

impl Hooks {
    /// Installs the subclass on `hwnd`, which belongs to the calling thread; `send` gets each forwarded message, on that
    /// thread.
    pub fn attach(hwnd: HWND, send: impl Fn(WindowMsg) + 'static) -> Result<Self, String> {
        let sender = Box::into_raw(Box::new(Box::new(send) as Send));
        // SAFETY: `sender` stays valid until the properties are removed (`subclass_proc`, `Drop`); the properties are set
        // before the procedure is swapped in, so it always finds them.
        unsafe {
            let old = GetWindowLongPtrW(hwnd, GWLP_WNDPROC);
            if old == 0
                || SetPropW(hwnd, PROP_PROC, Some(HANDLE(old as *mut c_void))).is_err()
                || SetPropW(hwnd, PROP_SEND, Some(HANDLE(sender.cast()))).is_err()
            {
                let _ = RemovePropW(hwnd, PROP_PROC);
                let _ = RemovePropW(hwnd, PROP_SEND);
                drop(Box::from_raw(sender));
                return Err("subclass the window".to_owned());
            }
            SetWindowLongPtrW(hwnd, GWLP_WNDPROC, subclass_proc as *const () as isize);
        }
        Ok(Self { hwnd })
    }
}

impl Drop for Hooks {
    fn drop(&mut self) {
        // A window that is already gone had its properties removed (and the sender freed) at `WM_NCDESTROY`, so nothing is
        // found then.
        // SAFETY: both properties were set by `attach`; the window procedure is read and written on the window's thread.
        unsafe {
            if GetPropW(self.hwnd, PROP_SEND).0.is_null() {
                return;
            }
            if GetWindowLongPtrW(self.hwnd, GWLP_WNDPROC) != subclass_proc as *const () as isize {
                // Another subclass was installed over ours: it calls our procedure, which needs both properties, so they
                // stay and are freed at `WM_NCDESTROY`.
                return;
            }
            if let Ok(old) = RemovePropW(self.hwnd, PROP_PROC) {
                SetWindowLongPtrW(self.hwnd, GWLP_WNDPROC, old.0 as isize);
            }
            if let Ok(send) = RemovePropW(self.hwnd, PROP_SEND) {
                drop(Box::from_raw(send.0.cast::<Send>()));
            }
        }
    }
}

#[cfg(test)]
mod tests;

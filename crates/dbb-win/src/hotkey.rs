//! A global hotkey on a thread of its own. Hotkeys belong to the message queue of the thread
//! that registers them, and a winit event loop does not surface `WM_HOTKEY`, so the thread
//! sleeps in `GetMessageW` and calls back on each press. Nothing polls.

use std::{sync::mpsc, thread};

use windows::Win32::UI::{
    Input::KeyboardAndMouse::{
        RegisterHotKey, HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, MOD_WIN,
    },
    WindowsAndMessaging::{GetMessageW, MSG, WM_HOTKEY},
};

/// Which modifier keys a hotkey needs. Auto-repeat is always off.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Modifiers {
    /// The Ctrl key.
    pub ctrl: bool,
    /// The Alt key.
    pub alt: bool,
    /// The Shift key.
    pub shift: bool,
    /// The Windows key.
    pub win: bool,
}

impl Modifiers {
    fn flags(self) -> HOT_KEY_MODIFIERS {
        let mut flags = MOD_NOREPEAT;
        if self.ctrl {
            flags |= MOD_CONTROL;
        }
        if self.alt {
            flags |= MOD_ALT;
        }
        if self.shift {
            flags |= MOD_SHIFT;
        }
        if self.win {
            flags |= MOD_WIN;
        }
        flags
    }
}

/// Registers the global hotkey `modifiers` + virtual key `vk` (an arbitrary `id` names it) on
/// a new thread and calls `on_press` on that thread for each press. Returns once the
/// registration has succeeded or failed; a key that another program owns is an `Err`.
pub fn spawn_hotkey(
    id: i32,
    modifiers: Modifiers,
    vk: u32,
    on_press: impl Fn() + Send + 'static,
) -> Result<(), String> {
    let (tx, rx) = mpsc::channel::<Result<(), String>>();
    thread::Builder::new()
        .name("hotkey".into())
        .spawn(move || {
            // SAFETY: a plain call with values only; a null window means "this thread's queue".
            let registered = unsafe { RegisterHotKey(None, id, modifiers.flags(), vk) };
            let ok = registered.is_ok();
            let _ = tx.send(registered.map_err(|e| format!("RegisterHotKey: {e}")));
            if !ok {
                return;
            }
            let mut msg = MSG::default();
            // SAFETY: `msg` is a live local; the call only writes through the pointer.
            while unsafe { GetMessageW(&mut msg, None, 0, 0) }.as_bool() {
                if msg.message == WM_HOTKEY {
                    on_press();
                }
            }
        })
        .map_err(|e| e.to_string())?;
    rx.recv().map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modifiers_map_to_flags_and_never_repeat() {
        assert_eq!(Modifiers::default().flags(), MOD_NOREPEAT);
        let all = Modifiers {
            ctrl: true,
            alt: true,
            shift: true,
            win: true,
        };
        assert_eq!(
            all.flags(),
            MOD_NOREPEAT | MOD_CONTROL | MOD_ALT | MOD_SHIFT | MOD_WIN
        );
        let ctrl_alt = Modifiers {
            ctrl: true,
            alt: true,
            ..Default::default()
        };
        assert_eq!(ctrl_alt.flags(), MOD_NOREPEAT | MOD_CONTROL | MOD_ALT);
    }
}

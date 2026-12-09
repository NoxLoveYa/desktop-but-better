//! Raw input of the popup windows, decoded (pure): the mouse buttons and the keys an input window turns into
//! [`Event`]s. The window procedure only calls these and queues the result; the rules are here so tests cover them.

use windows::Win32::UI::WindowsAndMessaging::{
    WM_KEYDOWN, WM_KEYUP, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDOWN, WM_MBUTTONUP,
    WM_RBUTTONDOWN, WM_RBUTTONUP, WM_SYSCHAR, WM_SYSKEYDOWN, WM_SYSKEYUP,
};

use super::Event;

const VK_MENU: u32 = 0x12;
const VK_LMENU: u32 = 0xA4;
const VK_RMENU: u32 = 0xA5;
const VK_F4: u32 = 0x73;
const VK_F10: u32 = 0x79;

impl Event {
    /// A button went down (left, right or middle).
    pub fn is_press(self) -> bool {
        matches!(self, Event::MouseDown { .. } | Event::MiddleDown { .. })
    }

    /// A button went up (left, right or middle).
    pub fn is_release(self) -> bool {
        matches!(self, Event::MouseUp { .. } | Event::MiddleUp { .. })
    }

    /// The pointer position of a button event, `None` for every other event.
    pub fn button_position(self) -> Option<(i32, i32)> {
        match self {
            Event::MouseDown { x, y, .. }
            | Event::MouseUp { x, y, .. }
            | Event::MiddleDown { x, y }
            | Event::MiddleUp { x, y } => Some((x, y)),
            _ => None,
        }
    }

    /// What a content that does not ask for the middle button ([`super::Content::wants_middle`]) is told: the middle
    /// button is a non-primary `MouseDown` / `MouseUp`, as it was before the middle events existed. Any other event is
    /// unchanged.
    pub fn without_middle(self) -> Event {
        match self {
            Event::MiddleDown { x, y } => Event::MouseDown {
                x,
                y,
                primary: false,
            },
            Event::MiddleUp { x, y } => Event::MouseUp {
                x,
                y,
                primary: false,
            },
            other => other,
        }
    }
}

/// The event of a mouse-button message at the screen position (`x`, `y`). `None`: not a button message.
pub(super) fn button_event(msg: u32, x: i32, y: i32) -> Option<Event> {
    Some(match msg {
        WM_LBUTTONDOWN => Event::MouseDown {
            x,
            y,
            primary: true,
        },
        WM_LBUTTONUP => Event::MouseUp {
            x,
            y,
            primary: true,
        },
        WM_RBUTTONDOWN => Event::MouseDown {
            x,
            y,
            primary: false,
        },
        WM_RBUTTONUP => Event::MouseUp {
            x,
            y,
            primary: false,
        },
        WM_MBUTTONDOWN => Event::MiddleDown { x, y },
        WM_MBUTTONUP => Event::MiddleUp { x, y },
        _ => return None,
    })
}

/// The message that passes the button press `event` on to a bar (`glass_window::press_to_bar`): the button-down message of
/// its button and that button's `MK_*` flag. `None` for anything that is not a press.
pub(super) fn press_for_bar(event: Event) -> Option<(u32, usize)> {
    const MK_LBUTTON: usize = 0x1;
    const MK_RBUTTON: usize = 0x2;
    const MK_MBUTTON: usize = 0x10;
    match event {
        Event::MouseDown { primary: true, .. } => Some((WM_LBUTTONDOWN, MK_LBUTTON)),
        Event::MouseDown { primary: false, .. } => Some((WM_RBUTTONDOWN, MK_RBUTTON)),
        Event::MiddleDown { .. } => Some((WM_MBUTTONDOWN, MK_MBUTTON)),
        _ => None,
    }
}

/// What a key message becomes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Keyed {
    /// This event for the content.
    Event(Event),
    /// Nothing for the content, and not for `DefWindowProc` either (so Alt alone never opens a system menu).
    Swallow,
}

fn is_alt(vk: u32) -> bool {
    matches!(vk, VK_MENU | VK_LMENU | VK_RMENU)
}

/// `SC_KEYMENU`: the system command that starts the menu mode of a window (Alt alone, F10, Alt+Space, Alt+letter).
const SC_KEYMENU: usize = 0xF100;

/// A `WM_SYSCOMMAND` with `wParam` `wp` that a content taking the Alt keys (`alt_keys`) or the text (`text`, which hears
/// F10 and so can be sent the menu command by it) must not hand to `DefWindowProc`: the menu mode it starts would refuse
/// every later `SetForegroundWindow` (a menu being active is one of the documented refusals). The low four bits of the
/// command belong to the system. `SC_CLOSE` (Alt+F4) is never swallowed.
pub(super) fn syscommand_swallowed(wp: usize, alt_keys: bool, text: bool) -> bool {
    (alt_keys || text) && wp & 0xFFF0 == SC_KEYMENU
}

/// Bit 30 of a key message's `lParam`: the key was down before this message (auto-repeat).
const REPEAT_BIT: isize = 1 << 30;

/// `event` as the content that is `text` (asks for [`super::Content::wants_text`]) hears it: a repeated [`Event::Key`]
/// (`lp`, the message's `lParam`, has the repeat bit) becomes [`Event::KeyRepeat`]. Anyone else, and any other event, is
/// unchanged.
pub(super) fn with_repeat(event: Event, lp: isize, text: bool) -> Event {
    match event {
        Event::Key(vk) if text && lp & REPEAT_BIT != 0 => Event::KeyRepeat(vk),
        other => other,
    }
}

/// The key message `msg` with the virtual key `vk`. `alt_keys`: the content asked for [`super::Content::wants_alt_keys`];
/// `text`: it asked for [`super::Content::wants_text`], and so hears F10 (Shift+F10 is its context menu key, and F10 is
/// always a system key). `None`: the message is not the host's (it goes to `DefWindowProc`, which is what Alt+F4 needs:
/// it stays a close request even for a content that takes the Alt keys).
pub(super) fn key_event(msg: u32, vk: u32, alt_keys: bool, text: bool) -> Option<Keyed> {
    match msg {
        WM_KEYDOWN => Some(Keyed::Event(Event::Key(vk))),
        WM_SYSKEYDOWN if alt_keys && vk != VK_F4 => Some(Keyed::Event(Event::Key(vk))),
        // Neither F10 message reaches `DefWindowProc`, which would start the menu mode (`SC_KEYMENU`) and so refuse
        // every later `SetForegroundWindow`. Every other system key of a text popup goes to it as before.
        WM_SYSKEYDOWN if text && vk == VK_F10 => Some(Keyed::Event(Event::Key(vk))),
        WM_SYSKEYUP if text && vk == VK_F10 => Some(Keyed::Swallow),
        WM_KEYUP | WM_SYSKEYUP if alt_keys && is_alt(vk) => Some(Keyed::Event(Event::AltUp)),
        WM_SYSKEYUP | WM_SYSCHAR if alt_keys => Some(Keyed::Swallow),
        _ => None,
    }
}

#[cfg(test)]
mod tests;

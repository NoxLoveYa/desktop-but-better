//! Pinning a popup: the pinned popup's foreground and pointer rules, apart from `host` (docs/shell-design.md 4.1).

use windows::Win32::UI::{
    Input::KeyboardAndMouse::{
        GetAsyncKeyState, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT, VK_LBUTTON, VK_MBUTTON,
        VK_RBUTTON,
    },
    WindowsAndMessaging::GetForegroundWindow,
};

use super::super::{
    dispatch::{hwnd, restore_foreground},
    options::stop_alt_keys,
    pin::{self, Hold, Mode},
    Event, Host,
};

impl Host {
    /// The active popup becomes pinned: the mouse and the foreground go back, nothing is held.
    pub(in crate::popup) fn pin(&mut self) {
        stop_alt_keys(self.windows[0].input_hwnd());
        // A pinned popup no longer follows the text field (`follow_content`): nothing of it is left behind.
        self.end_text();
        self.release();
        self.windows[0].set_activatable(false);
        // SAFETY: a plain call.
        let nobody_in_front = unsafe { GetForegroundWindow() }.0.is_null();
        if pin::should_restore(
            self.previous,
            false,
            false,
            false,
            self.foreground_is_ours(),
            nobody_in_front,
        ) {
            restore_foreground(self.previous);
        }
        self.previous = 0;
        self.mode = self.mode.pin();
    }

    /// The pinned popup becomes the active one: it takes the foreground and the mouse like a popup just opened.
    /// `user_window`: the window the user had (`Hosts::user_window`), 0 when unknown.
    pub(in crate::popup) fn unpin(&mut self, user_window: isize) {
        self.mode = self.mode.unpin();
        self.windows[0].set_activatable(true);
        if !self.foreground_is_ours() {
            if user_window != 0 {
                self.previous = user_window;
            }
            if !self.windows[0].activate() {
                log::warn!("popup: the foreground was not given to the unpinned popup; keyboard input will not reach it");
            }
        }
        self.release();
        if self.mode.captures_at_open(self.content.holds_mouse()) {
            self.capture();
        }
    }

    /// A press on a pinned popup: it takes the foreground so the keyboard reaches it, remembering the window it took it
    /// from (`user_window`, see `Hosts::user_window`: never another pinned popup). It lets go when the user goes elsewhere
    /// (`disengage`).
    fn engage(&mut self, user_window: isize) {
        if !self.foreground_is_ours() && user_window != 0 {
            self.previous = user_window;
        }
        self.windows[0].set_activatable(true);
        if !self.windows[0].activate() {
            log::warn!("popup: the foreground was not given to the pinned popup; keyboard input will not reach it");
        }
        self.mode = Mode::Pinned { engaged: true };
    }

    pub(in crate::popup) fn disengage(&mut self) {
        // The foreground went elsewhere (to the user's program, or to another pinned popup that took the window over):
        // nothing is left to give back.
        self.previous = 0;
        self.windows[0].set_activatable(false);
        self.mode = Mode::Pinned { engaged: false };
    }

    /// What a pinned popup does with the pointer: it learns that the pointer left, and a press holds the capture until the
    /// button goes up (a slider drag goes on outside the popup).
    pub(in crate::popup) fn pinned_pointer(&mut self, event: Event, user_window: isize) {
        match event {
            Event::MouseMove { .. } if !self.tracking => {
                let mut track = TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd(self.windows[0].input_hwnd()),
                    dwHoverTime: 0,
                };
                // SAFETY: a live local and our window; the message `WM_MOUSELEAVE` comes once.
                self.tracking = unsafe { TrackMouseEvent(&mut track) }.is_ok();
            }
            event if event.is_press() => {
                if self.mode.press_engages() && self.content.engages() {
                    self.engage(user_window);
                }
                self.hold_for_press(event);
            }
            event => self.hold_for_press(event),
        }
    }

    /// A press holds the capture until the last button goes up (`Mode::hold`: a pinned popup, or an active one that does
    /// not hold the mouse at rest, so the bars hear the pointer). Any other event does nothing.
    pub(in crate::popup) fn hold_for_press(&mut self, event: Event) {
        match self
            .mode
            .hold(self.content.holds_mouse(), event, any_button_down)
        {
            Hold::Take => {
                if !self.captured || !self.has_capture() {
                    self.capture();
                }
            }
            Hold::Release => self.release(),
            Hold::Keep => {}
        }
    }
}

/// Is the left, right or middle button down now (the physical state, whichever way the buttons are swapped)?
fn any_button_down() -> bool {
    // SAFETY: a plain call; the high bit of the result is "down".
    [VK_LBUTTON, VK_RBUTTON, VK_MBUTTON]
        .into_iter()
        .any(|vk| unsafe { GetAsyncKeyState(i32::from(vk.0)) } < 0)
}

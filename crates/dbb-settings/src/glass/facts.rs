//! What the window's own messages say about it (`docs/settings-glass.md` 4.4): minimised, hidden, inside a move or size
//! loop. The hook ([`super::hooks`]) forwards the messages as [`WindowMsg`]; [`Facts`] keeps their state. Option B needs
//! none of it (the body is DWM's, and it follows the window by itself); refraction (P5) pauses its capture source while
//! [`Facts::paused`] is true and uses the other messages to re-raise the mirror and re-read the environment.

/// A window message the glass window forwards, never consuming it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowMsg {
    EnterSizeMove,
    ExitSizeMove,
    /// `WM_SIZE`: the window was minimised (`true`) or restored or maximised (`false`).
    Minimised(bool),
    /// `WM_SHOWWINDOW`: the window was shown (`true`) or hidden.
    Shown(bool),
    /// `WM_WINDOWPOSCHANGED` with a z-order change: another window came above or below.
    ZOrder,
    /// `WM_SETTINGCHANGE`: a system setting changed (high contrast, theme).
    SettingChange,
    /// `WM_POWERBROADCAST`: the power state changed (energy saver).
    Power,
}

/// The state the window's messages describe.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Facts {
    pub minimised: bool,
    pub hidden: bool,
    pub in_size_move: bool,
}

impl Facts {
    /// Takes `msg` in. `true` when the state changed.
    pub fn apply(&mut self, msg: WindowMsg) -> bool {
        let before = *self;
        match msg {
            WindowMsg::EnterSizeMove => self.in_size_move = true,
            WindowMsg::ExitSizeMove => self.in_size_move = false,
            WindowMsg::Minimised(on) => self.minimised = on,
            WindowMsg::Shown(on) => self.hidden = !on,
            WindowMsg::ZOrder | WindowMsg::SettingChange | WindowMsg::Power => {}
        }
        *self != before
    }

    /// No glass work is wanted: the window is not seen, or the user is moving or sizing it.
    pub fn paused(&self) -> bool {
        self.minimised || self.hidden || self.in_size_move
    }
}

#[cfg(test)]
mod tests;

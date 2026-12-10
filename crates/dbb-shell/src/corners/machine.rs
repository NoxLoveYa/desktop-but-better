//! The rule of a corner visit (`docs/dock-extras.md` 6.4) and the wire format of the messages a corner window posts. Pure.
//!
//! `Enter` arms; `Dwell` fires when armed, no button is held, no fullscreen app runs on the monitor, the session is not
//! locked and no popup of ours holds the mouse; firing disarms; `Leave` rearms; a button disarms for the visit. The
//! window procedure itself cancels the hover on a button, so the rule has no step for it.

/// What happened on a corner window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CornerEvent {
    /// The cursor entered the window.
    Enter,
    /// The cursor rested for the delay; `buttons`: a mouse button was held then.
    Dwell { buttons: bool },
    /// The cursor left the window.
    Leave,
    /// A button was pressed or released on the window.
    Button,
}

/// What the app does after an event.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Nothing,
    /// Run the corner's action.
    Fire,
}

/// The state of one corner window: whether this visit may still fire.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Visit {
    armed: bool,
}

/// What the app knows that the window does not.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Facts {
    /// A fullscreen app runs on the corner's monitor.
    pub fullscreen: bool,
    /// The session is locked.
    pub locked: bool,
    /// A popup of ours is open.
    pub popup_open: bool,
}

/// Applies `e` to the visit of one corner.
pub fn on_event(v: &mut Visit, e: CornerEvent, facts: &Facts) -> Step {
    match e {
        CornerEvent::Enter | CornerEvent::Leave => {
            v.armed = true;
            Step::Nothing
        }
        CornerEvent::Button => {
            v.armed = false;
            Step::Nothing
        }
        CornerEvent::Dwell { buttons } => {
            if v.armed && !buttons && !facts.fullscreen && !facts.locked && !facts.popup_open {
                v.armed = false;
                Step::Fire
            } else {
                Step::Nothing
            }
        }
    }
}

/// What a corner window posts to the app (`WM_APP_CORNER`: `wParam` = the window, `lParam` = [`Posted::pack`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Posted {
    pub kind: Kind,
    /// The `MK_*` flags of the mouse message the event came from.
    pub keys: u16,
    /// The button message (`WM_LBUTTONDOWN` ...) of a [`Kind::Button`], else 0.
    pub msg: u32,
}

/// The kind of a [`Posted`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Leave = 0,
    Enter = 1,
    Dwell = 2,
    Button = 3,
}

/// `MK_LBUTTON | MK_RBUTTON | MK_MBUTTON | MK_XBUTTON1 | MK_XBUTTON2`.
const MK_BUTTONS: u16 = 0x1 | 0x2 | 0x10 | 0x20 | 0x40;

impl Posted {
    pub fn pack(self) -> isize {
        (u64::from(self.kind as u8) | (u64::from(self.keys) << 8) | (u64::from(self.msg) << 32))
            as isize
    }

    pub fn unpack(lparam: isize) -> Self {
        let v = lparam as u64;
        let kind = match v as u8 {
            1 => Kind::Enter,
            2 => Kind::Dwell,
            3 => Kind::Button,
            _ => Kind::Leave,
        };
        Self {
            kind,
            keys: (v >> 8) as u16,
            msg: (v >> 32) as u32,
        }
    }

    /// The event for [`on_event`].
    pub fn event(self) -> CornerEvent {
        match self.kind {
            Kind::Enter => CornerEvent::Enter,
            Kind::Dwell => CornerEvent::Dwell {
                buttons: self.keys & MK_BUTTONS != 0,
            },
            Kind::Leave => CornerEvent::Leave,
            Kind::Button => CornerEvent::Button,
        }
    }
}

#[cfg(test)]
mod tests;

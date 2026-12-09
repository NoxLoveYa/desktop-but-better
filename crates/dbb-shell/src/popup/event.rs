//! The input events of a popup's content (popup::Content::event).

/// An input event for the content. Positions are screen pixels (virtual desktop).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    MouseMove {
        x: i32,
        y: i32,
    },
    /// A button went down on the glass (a press outside the glass dismisses the popup before the content sees it).
    /// `primary`: the left button; the right button is not. The middle button arrives here as a non-primary press too,
    /// unless the content asks for [`Event::MiddleDown`] ([`super::Content::wants_middle`]).
    MouseDown {
        x: i32,
        y: i32,
        primary: bool,
    },
    MouseUp {
        x: i32,
        y: i32,
        primary: bool,
    },
    /// The middle button went down / up on the glass. Only for a content with [`super::Content::wants_middle`]; the others hear
    /// a non-primary `MouseDown` / `MouseUp`, as before.
    MiddleDown {
        x: i32,
        y: i32,
    },
    MiddleUp {
        x: i32,
        y: i32,
    },
    /// The wheel turned with the pointer at (`x`, `y`): `delta` in wheel units (120 per notch, positive away from the
    /// user).
    Wheel {
        x: i32,
        y: i32,
        delta: i32,
    },
    /// Alt went up. Only for a content with [`super::Content::wants_alt_keys`].
    AltUp,
    /// A key went down: the virtual-key code (`VK_*`).
    Key(u32),
    /// A key that was already down went down again (auto-repeat: bit 30 of `WM_KEYDOWN`'s `lParam`), for a content that
    /// asks for text ([`super::Content::wants_text`]). Every other content hears the repeat as [`Event::Key`], as before, so
    /// holding an arrow key still moves a menu; a text content gets the two apart (a held Enter must never act twice).
    KeyRepeat(u32),
    /// A character was typed (not control characters). A surrogate pair arrives as the one character it is.
    Char(char),
    /// One tick of the popup's frame clock, only while [`super::Content::animating`] is `true`: `now` is the compositor's time
    /// (QPC, 100 ns) to evaluate the animation at. The host draws after it only when the monitor's frame limit says a
    /// frame is due (the tick that ends the run always draws). `now == i64::MAX` means "finish now" (no clock could be
    /// made, see [`super::Content::animating`]).
    Frame {
        now: i64,
    },
    /// The timer the content armed ran out.
    Timer,
    /// The mouse capture or the focus was lost while the popup keeps the foreground: a press or a drag in progress
    /// will not get its button-up, so the content lets it go.
    CaptureLost,
}

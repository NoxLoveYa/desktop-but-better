//! Text input of the popup host (docs/start-launcher.md 8.4): the characters a text field gets (`WM_CHAR` pairs surrogates
//! before it becomes an [`Event::Char`](super::Event::Char)), which window `TranslateMessage` is for
//! ([`wants_text`]), and where the hidden system caret and the IME's windows go (decided here, pure, and put there by
//! [`apply_caret`]). The popup has no edit control: the field is the content's own, so the host only tells Windows where
//! the text is being typed, which is where the IME, the emoji panel (Win+.) and Magnifier look.

use std::cell::Cell;

use dbb_win::backdrop::Rect;
use windows::Win32::{
    Foundation::{HWND, POINT, RECT},
    Graphics::Gdi::ScreenToClient,
    UI::{
        Input::Ime::{
            ImmGetContext, ImmReleaseContext, ImmSetCandidateWindow, ImmSetCompositionWindow,
            CANDIDATEFORM, CFS_CANDIDATEPOS, CFS_POINT, COMPOSITIONFORM,
        },
        WindowsAndMessaging::{CreateCaret, DestroyCaret, SetCaretPos},
    },
};

thread_local! {
    /// The first input window of the active popup while its content asks for text (`Content::wants_text`), 0: none. A
    /// plain cell: the message loop reads it between two messages and must not depend on the host list
    /// (`popup::wants_text`).
    pub(super) static TEXT_WINDOW: Cell<isize> = const { Cell::new(0) };
    /// The high surrogate of a `WM_CHAR` pair that is waiting for its low half (0: none).
    static HIGH: Cell<u16> = const { Cell::new(0) };
}

/// The active popup's first input window `window` asks (`wants`) or stops asking for text. A window that never asked
/// leaves the cell alone when it says no; one that had it also drops the half surrogate pair typed meanwhile (the
/// pending half is the thread's, so another popup's is never touched).
pub(super) fn set_wanting(window: isize, wants: bool) {
    if wants {
        TEXT_WINDOW.set(window);
    } else if TEXT_WINDOW.get() == window {
        TEXT_WINDOW.set(0);
        forget_pending();
    }
}

/// What a `WM_CHAR` with `unit` (a UTF-16 code unit) is, given the high surrogate `pending` that came before it: the
/// new pending half and the character, if there is one. A pair gives its character once; a lone surrogate gives none (it
/// is not a character, and `char::from_u32` would refuse it); a high surrogate followed by something else is dropped; a
/// control character gives none.
pub(super) fn pair(pending: Option<u16>, unit: u16) -> (Option<u16>, Option<char>) {
    match unit {
        0xD800..=0xDBFF => (Some(unit), None),
        0xDC00..=0xDFFF => (
            None,
            pending.and_then(|high| char::decode_utf16([high, unit]).next().and_then(Result::ok)),
        ),
        _ => (
            None,
            char::from_u32(u32::from(unit)).filter(|c| !c.is_control()),
        ),
    }
}

/// The character the `WM_CHAR` of `wparam` completes, if any: a high surrogate waits here for the low one.
pub(super) fn typed_char(wparam: usize) -> Option<char> {
    let Ok(unit) = u16::try_from(wparam) else {
        return None;
    };
    let pending = Some(HIGH.get()).filter(|h| *h != 0);
    let (next, c) = pair(pending, unit);
    HIGH.set(next.unwrap_or(0));
    c
}

/// A half pair does not carry into the next popup.
fn forget_pending() {
    HIGH.set(0);
}

/// What to do with the system caret for the rectangle the content wants it at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum CaretStep {
    /// The rectangle did not change: nothing is called.
    Keep,
    /// A caret of this size (and its place): none yet, or another size.
    Create(Rect),
    /// The same caret, somewhere else.
    Move(Rect),
    /// The content has no caret any more.
    Remove,
}

/// Where the caret and the IME windows were put last, so they are put again only when the rectangle changed.
#[derive(Debug, Default)]
pub(super) struct CaretTracker {
    placed: Option<Rect>,
}

impl CaretTracker {
    /// What `wanted` (`Content::caret`, screen pixels) needs done, and remembers it.
    pub(super) fn step(&mut self, wanted: Option<Rect>) -> CaretStep {
        let step = match (self.placed, wanted) {
            (old, new) if old == new => CaretStep::Keep,
            (_, None) => CaretStep::Remove,
            (Some(old), Some(new))
                if (old.width(), old.height()) == (new.width(), new.height()) =>
            {
                CaretStep::Move(new)
            }
            (_, Some(new)) => CaretStep::Create(new),
        };
        self.placed = wanted;
        step
    }

    /// A caret is placed (the popup must remove it when it ends).
    pub(super) fn is_placed(&self) -> bool {
        self.placed.is_some()
    }
}

/// Does `step` on the input window `window`: a hidden caret (made, moved and never shown: `ShowCaret` would blink a bar
/// over our own drawing) and the IME's composition and candidate windows next to it.
pub(super) fn apply_caret(window: isize, step: CaretStep) {
    let hwnd = HWND(window as *mut _);
    match step {
        CaretStep::Keep => {}
        CaretStep::Create(at) => {
            // SAFETY: our window, on this thread; a bitmap of none makes a solid caret of this size.
            if let Err(e) =
                unsafe { CreateCaret(hwnd, None, at.width().max(1), at.height().max(1)) }
            {
                log::debug!("popup: CreateCaret: {e}");
            }
            place(hwnd, at);
        }
        CaretStep::Move(at) => place(hwnd, at),
        CaretStep::Remove => {
            // SAFETY: a plain call; the caret, if any, is this thread's.
            let _ = unsafe { DestroyCaret() };
        }
    }
}

/// The caret and the IME windows at `at`: the composition string where the text goes in, the candidate list under it.
fn place(hwnd: HWND, at: Rect) {
    let mut start = POINT {
        x: at.left,
        y: at.top,
    };
    // SAFETY: `start` is a live local and the window is ours; on failure the screen position stays (wrong only for a
    // dying window).
    let _ = unsafe { ScreenToClient(hwnd, &mut start) };
    // SAFETY: a plain call on this thread's caret.
    let _ = unsafe { SetCaretPos(start.x, start.y) };
    let below = POINT {
        x: start.x,
        y: start.y + at.height(),
    };
    // SAFETY: the context belongs to our window and is released below; both forms are live locals.
    unsafe {
        let himc = ImmGetContext(hwnd);
        if himc.is_invalid() {
            return;
        }
        let composition = COMPOSITIONFORM {
            dwStyle: CFS_POINT,
            ptCurrentPos: start,
            rcArea: RECT::default(),
        };
        let _ = ImmSetCompositionWindow(himc, &composition);
        let candidates = CANDIDATEFORM {
            dwIndex: 0,
            dwStyle: CFS_CANDIDATEPOS,
            ptCurrentPos: below,
            rcArea: RECT::default(),
        };
        let _ = ImmSetCandidateWindow(himc, &candidates);
        let _ = ImmReleaseContext(hwnd, himc);
    }
}

#[cfg(test)]
mod tests;

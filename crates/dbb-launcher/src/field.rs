//! The text field editing model: caret, selection, surrogate-safe edits (§8.4).
//!
//! The text is a `String`; the caret and the anchor are reported in UTF-16 units (what `dbb_win::text` and the window
//! messages count in) but every step moves by whole `char`s, so a surrogate pair is never split. Steps are per code
//! point, not per grapheme cluster: combining sequences, ZWJ emoji and flags are edited one code point at a time in v1
//! (no new dependency for a segmenter). The selection runs between the anchor and the caret; with no selection they
//! are equal.

/// The longest paste taken, in characters (§8.3).
pub const PASTE_MAX_CHARS: usize = 256;
/// The most characters the field holds in total, typed or pasted.
pub const TEXT_MAX_CHARS: usize = 256;

/// An editing key, already decoded by the caller (Ctrl and Shift state folded into the variant).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditKey {
    /// Left arrow; `word` is Ctrl+Left, `extend` is Shift (grow the selection).
    Left { word: bool, extend: bool },
    /// Right arrow; `word` is Ctrl+Right, `extend` is Shift.
    Right { word: bool, extend: bool },
    /// Home; `extend` is Shift.
    Home { extend: bool },
    /// End; `extend` is Shift.
    End { extend: bool },
    /// Backspace; `word` is Ctrl+Backspace.
    Backspace { word: bool },
    /// Delete; `word` is Ctrl+Delete.
    Delete { word: bool },
}

/// The query text with its caret and selection anchor.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Field {
    text: String,
    /// Byte offsets, always on a char boundary.
    caret: usize,
    anchor: usize,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Class {
    Space,
    Word,
    Other,
}

fn class(c: char) -> Class {
    if c.is_whitespace() {
        Class::Space
    } else if c.is_alphanumeric() || c == '_' {
        Class::Word
    } else {
        Class::Other
    }
}

/// A paste as the field takes it: line breaks and tabs become one space each (CRLF is one break), other control
/// characters are dropped, at most [`PASTE_MAX_CHARS`] characters stay.
fn clean_paste(s: &str) -> String {
    let mut out = String::new();
    let mut count = 0;
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        let c = match c {
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                ' '
            }
            '\n' | '\t' => ' ',
            c if c.is_control() => continue,
            c => c,
        };
        if count == PASTE_MAX_CHARS {
            break;
        }
        out.push(c);
        count += 1;
    }
    out
}

impl Field {
    /// The query text.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// The caret, in UTF-16 units.
    pub fn caret(&self) -> usize {
        self.utf16_at(self.caret)
    }

    /// The selection anchor, in UTF-16 units (equal to the caret when nothing is selected).
    pub fn anchor(&self) -> usize {
        self.utf16_at(self.anchor)
    }

    /// The selected text (empty when nothing is selected).
    pub fn selected(&self) -> &str {
        &self.text[self.caret.min(self.anchor)..self.caret.max(self.anchor)]
    }

    /// Whether the text is empty.
    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    /// Selects the whole text, the caret at its end.
    pub fn select_all(&mut self) {
        self.anchor = 0;
        self.caret = self.text.len();
    }

    /// Empties the field.
    pub fn clear(&mut self) {
        self.text.clear();
        self.caret = 0;
        self.anchor = 0;
    }

    /// Types `s` at the caret, replacing the selection. Control characters are ignored (a `WM_CHAR` for Enter,
    /// Backspace or Tab never reaches the text). Characters beyond [`TEXT_MAX_CHARS`] in total are dropped.
    pub fn insert(&mut self, s: &str) {
        let s: String = s.chars().filter(|c| !c.is_control()).collect();
        self.replace_selection(&s);
    }

    /// Pastes `s`: line breaks become spaces and only the first [`PASTE_MAX_CHARS`] characters are taken (and never
    /// more than [`TEXT_MAX_CHARS`] in the field).
    pub fn paste(&mut self, s: &str) {
        self.replace_selection(&clean_paste(s));
    }

    /// Applies an editing key. `true` when the text, the caret or the selection changed.
    pub fn key(&mut self, k: EditKey) -> bool {
        let before = (self.caret, self.anchor, self.text.len());
        match k {
            EditKey::Left { word, extend } => self.step(false, word, extend),
            EditKey::Right { word, extend } => self.step(true, word, extend),
            EditKey::Home { extend } => self.move_to(0, extend),
            EditKey::End { extend } => self.move_to(self.text.len(), extend),
            EditKey::Backspace { word } => self.delete(false, word),
            EditKey::Delete { word } => self.delete(true, word),
        }
        // A delete that leaves the lengths equal cannot happen: it always removes at least one byte.
        before != (self.caret, self.anchor, self.text.len())
    }

    fn utf16_at(&self, byte: usize) -> usize {
        self.text[..byte].chars().map(char::len_utf16).sum()
    }

    /// Replaces the selection with `s`, cut so the whole text stays within [`TEXT_MAX_CHARS`].
    fn replace_selection(&mut self, s: &str) {
        let (lo, hi) = (self.caret.min(self.anchor), self.caret.max(self.anchor));
        let kept = self.text[..lo].chars().count() + self.text[hi..].chars().count();
        let room = TEXT_MAX_CHARS.saturating_sub(kept);
        let end = s.char_indices().nth(room).map_or(s.len(), |(i, _)| i);
        let s = &s[..end];
        self.text.replace_range(lo..hi, s);
        self.caret = lo + s.len();
        self.anchor = self.caret;
    }

    fn move_to(&mut self, pos: usize, extend: bool) {
        self.caret = pos;
        if !extend {
            self.anchor = pos;
        }
    }

    /// A plain arrow with a selection collapses it to its near edge instead of moving.
    fn step(&mut self, forward: bool, word: bool, extend: bool) {
        if !extend && self.caret != self.anchor {
            let edge = if forward {
                self.caret.max(self.anchor)
            } else {
                self.caret.min(self.anchor)
            };
            self.move_to(edge, false);
            return;
        }
        let pos = self.target(forward, word);
        self.move_to(pos, extend);
    }

    fn delete(&mut self, forward: bool, word: bool) {
        if self.caret == self.anchor {
            self.anchor = self.target(forward, word);
        }
        self.replace_selection("");
    }

    /// Where the caret would go from here: one char, or one word.
    fn target(&self, forward: bool, word: bool) -> usize {
        match (forward, word) {
            (false, false) => self.text[..self.caret]
                .char_indices()
                .next_back()
                .map_or(0, |(i, _)| i),
            (true, false) => {
                self.caret
                    + self.text[self.caret..]
                        .chars()
                        .next()
                        .map_or(0, char::len_utf8)
            }
            (false, true) => self.word_left(),
            (true, true) => self.word_right(),
        }
    }

    /// Back over spaces, then over one run of the same class.
    fn word_left(&self) -> usize {
        let mut pos = self.caret;
        let mut chars = self.text[..pos].chars().rev().peekable();
        while let Some(c) = chars.next_if(|c| class(*c) == Class::Space) {
            pos -= c.len_utf8();
        }
        if let Some(&first) = chars.peek() {
            let k = class(first);
            while let Some(c) = chars.next_if(|c| class(*c) == k) {
                pos -= c.len_utf8();
            }
        }
        pos
    }

    /// Forward over one run of the same class, then over spaces: the start of the next word.
    fn word_right(&self) -> usize {
        let mut pos = self.caret;
        let mut chars = self.text[pos..].chars().peekable();
        if let Some(&first) = chars.peek() {
            let k = class(first);
            if k != Class::Space {
                while let Some(c) = chars.next_if(|c| class(*c) == k) {
                    pos += c.len_utf8();
                }
            }
        }
        while let Some(c) = chars.next_if(|c| class(*c) == Class::Space) {
            pos += c.len_utf8();
        }
        pos
    }
}

#[cfg(test)]
mod tests;

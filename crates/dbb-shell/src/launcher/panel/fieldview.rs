//! The search field's view of its text (pure): where the visible part starts so a long query keeps its caret in sight
//! (`docs/start-launcher.md` 8.4: `Geometry::caret_rect` only clamps, scrolling is the panel's job), the UTF-16
//! positions of the field model as byte positions, and the initials of the account disc.

/// The byte offset of the UTF-16 position `units` of `text` (the field model counts UTF-16 units); the end of the text
/// when `units` is past it.
pub(super) fn byte_of(text: &str, units: usize) -> usize {
    let mut seen = 0;
    for (i, c) in text.char_indices() {
        if seen >= units {
            return i;
        }
        seen += c.len_utf16();
    }
    text.len()
}

fn prev_boundary(text: &str, at: usize) -> usize {
    (0..at)
        .rev()
        .find(|i| text.is_char_boundary(*i))
        .unwrap_or(0)
}

fn next_boundary(text: &str, at: usize) -> usize {
    (at + 1..=text.len())
        .find(|i| text.is_char_boundary(*i))
        .unwrap_or(text.len())
}

/// Where the visible part of `text` starts (a byte offset) so the part from there to the caret (`caret`, a byte offset)
/// is at most `avail` px wide: the caret stays in the field. `prev`: where it started the last time, kept while it works,
/// so typing at the end scrolls one character at a time and moving the caret inside the visible part never moves the
/// text. When the rest of the text from `prev` is short enough to leave room, the start moves back (after a Backspace).
/// `width` measures a piece of text.
pub(super) fn first_visible(
    text: &str,
    caret: usize,
    prev: usize,
    avail: i32,
    width: &dyn Fn(&str) -> i32,
) -> usize {
    let caret = caret.min(text.len());
    let mut start = prev.min(caret);
    while !text.is_char_boundary(start) {
        start -= 1;
    }
    while start < caret && width(&text[start..caret]) > avail {
        start = next_boundary(text, start);
    }
    while start > 0 {
        let before = prev_boundary(text, start);
        if width(&text[before..]) > avail {
            break;
        }
        start = before;
    }
    start
}

/// The letters of the account disc: the first letter of the first and of the last word of the name, in capitals ("?" for
/// a name with none).
pub(super) fn initials(name: &str) -> String {
    let letter = |w: &str| w.chars().find(|c| c.is_alphanumeric());
    let mut words = name.split_whitespace();
    let first = words.next().and_then(letter);
    let last = words.last().and_then(letter);
    let mut out: String = first
        .into_iter()
        .chain(last)
        .flat_map(char::to_uppercase)
        .collect();
    if out.is_empty() {
        out.push('?');
    }
    out
}

#[cfg(test)]
mod tests;

//! Text folding for search (§4.1): marks dropped, lower-cased, word starts kept.
//!
//! The Windows-side producer decomposes the text first (`dbb_win::nls::decompose`, NFD); this module only drops the
//! combining marks and lower-cases, so "Café" and "cafe" fold to the same text.

use crate::catalog::Folded;

/// Whether `c` separates words (any whitespace, `-`, `_`, `.`).
pub fn is_separator(c: char) -> bool {
    matches!(c, '-' | '_' | '.') || c.is_whitespace()
}

/// The combining mark blocks of §4.1: U+0300–036F, 1AB0–1AFF, 1DC0–1DFF, 20D0–20FF, FE20–FE2F.
pub(crate) fn is_mark(c: char) -> bool {
    matches!(u32::from(c), 0x0300..=0x036F | 0x1AB0..=0x1AFF | 0x1DC0..=0x1DFF | 0x20D0..=0x20FF | 0xFE20..=0xFE2F)
}

/// Folds already decomposed text. `Folded::word_starts` are byte offsets into `Folded::text`; a word starts at the
/// first non-separator after a separator (or at the start), at a lower→upper case change ("iPhone": `i`, `phone`) and
/// before the last capital of a capital run followed by lower case ("VSCode": `vs`, `code`).
pub fn fold(decomposed: &str) -> Folded {
    let mut text = String::with_capacity(decomposed.len());
    let mut word_starts = Vec::new();
    let mut chars = decomposed.chars().filter(|c| !is_mark(*c)).peekable();
    let mut prev: Option<char> = None;
    let mut at_separator = true;
    while let Some(c) = chars.next() {
        if is_separator(c) {
            at_separator = true;
        } else {
            let next_lower = chars.peek().is_some_and(|n| n.is_lowercase());
            let case_split = c.is_uppercase()
                && prev.is_some_and(|p| p.is_lowercase() || (p.is_uppercase() && next_lower));
            if at_separator || case_split {
                word_starts.push(text.len() as u32);
            }
            at_separator = false;
        }
        text.extend(c.to_lowercase().filter(|l| !is_mark(*l)));
        prev = Some(c);
    }
    Folded { text, word_starts }
}

#[cfg(test)]
mod tests;

//! The decomposed form of the query, for folding (§4.1).
//!
//! `dbb_win::nls::decompose` is not pure, so the caller passes every typed or pasted text in both forms. This table
//! remembers how each character decomposed, so the whole query (after a Backspace, a cut, a clear) can be decomposed
//! again without asking. A character it never saw stands for itself.

use std::collections::HashMap;

use crate::fold::fold;

#[derive(Clone, Debug, Default)]
pub(super) struct Decomp(HashMap<char, String>);

/// Whether `c` is a combining mark (the folding drops it; a mark alone folds to nothing).
fn is_mark(c: char) -> bool {
    fold(c.encode_utf8(&mut [0; 4])).text.is_empty()
}

/// A decomposed text cut into base-plus-marks clusters.
fn clusters(decomposed: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for c in decomposed.chars() {
        match out.last_mut() {
            Some(last) if is_mark(c) => last.push(c),
            _ => out.push(c.to_string()),
        }
    }
    out
}

impl Decomp {
    /// Learns from one text. One typed character maps to the whole decomposed text; a paste maps character by
    /// character when each character decomposed to one cluster (otherwise nothing is learned: those characters then
    /// stand for themselves).
    pub(super) fn learn(&mut self, raw: &str, decomposed: &str) {
        let mut chars = raw.chars();
        if let (Some(c), None) = (chars.next(), chars.next()) {
            self.remember(c, decomposed);
            return;
        }
        let parts = clusters(decomposed);
        if parts.len() == raw.chars().count() {
            for (c, part) in raw.chars().zip(&parts) {
                self.remember(c, part);
            }
        }
    }

    fn remember(&mut self, c: char, decomposed: &str) {
        if !decomposed.chars().eq(std::iter::once(c)) {
            self.0.insert(c, decomposed.to_owned());
        }
    }

    /// `text` with every character as it decomposed.
    pub(super) fn apply(&self, text: &str) -> String {
        let mut out = String::with_capacity(text.len());
        for c in text.chars() {
            match self.0.get(&c) {
                Some(d) => out.push_str(d),
                None => out.push(c),
            }
        }
        out
    }
}

//! The decomposed form of the query, for folding (§4.1).
//!
//! `dbb_win::nls::decompose` is not pure, so the caller passes a per-character `decompose` with every typed or
//! pasted text. This table asks it once for each character the query ever held and keeps the answer, so the whole
//! query (after a Backspace, a cut, a paste, a clear) can be decomposed again without asking. A character it never
//! saw stands for itself.

use std::collections::HashMap;

#[derive(Clone, Debug, Default)]
pub(super) struct Decomp(HashMap<char, String>);

impl Decomp {
    /// Asks `decompose` about every character of `text` that is not known yet.
    pub(super) fn learn(&mut self, text: &str, decompose: &dyn Fn(char) -> String) {
        for c in text.chars() {
            self.0.entry(c).or_insert_with(|| decompose(c));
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

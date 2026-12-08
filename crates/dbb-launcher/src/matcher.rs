//! The match tiers and scores of a name against a query (§4.1).

use crate::catalog::Folded;
use crate::fold::is_separator;

/// How a query matched a string, best first (the derived order is the strength order).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Tier {
    Fuzzy,
    Substring,
    Initials,
    WordPrefix,
    Prefix,
    Exact,
}

impl Tier {
    /// Power and update actions only match at these tiers (§4.1 kind rule): word prefix and better, never fuzzy.
    pub fn is_strong(self) -> bool {
        self >= Tier::WordPrefix
    }
}

/// The score a keyword match loses against the same tier on the name.
pub const KEYWORD_PENALTY: i32 = 150;

/// The words of a folded text: from each word start to the next, without trailing separators; empty words are
/// skipped. A text with no word starts is one word. A hand-built `Folded` with offsets that are out of range or not on
/// a character boundary gives no word for them instead of a panic.
fn words(f: &Folded) -> impl Iterator<Item = &str> {
    let starts: &[u32] = if f.word_starts.is_empty() && !f.text.is_empty() {
        &[0]
    } else {
        &f.word_starts
    };
    (0..starts.len())
        .filter_map(move |i| {
            let from = starts[i] as usize;
            let to = starts.get(i + 1).map_or(f.text.len(), |n| *n as usize);
            f.text.get(from..to)
        })
        .map(|w| w.trim_end_matches(is_separator))
        .filter(|w| !w.is_empty())
}

/// Whether the query has a character to match: a text of only whitespace and separators (`.`, `-`, `_`) has none.
pub fn has_word_chars(query: &Folded) -> bool {
    query.text.chars().any(|c| !is_separator(c))
}

/// Each query word prefixes a name word, in order. A query with no words matches nothing.
fn words_prefix_in_order(name: &Folded, query: &Folded) -> bool {
    let mut name_words = words(name);
    let mut query_words = words(query).peekable();
    query_words.peek().is_some() && query_words.all(|q| name_words.any(|w| w.starts_with(q)))
}

/// The query equals the initials of the name's words (separators of the query ignored).
fn is_initials(name: &Folded, query: &Folded) -> bool {
    let mut q = query.text.chars().filter(|c| !is_separator(*c)).peekable();
    q.peek().is_some() && words(name).filter_map(|w| w.chars().next()).eq(q)
}

/// The fuzzy score: the query is a subsequence of the name within a span of at most three query lengths; each skipped
/// character inside the best (shortest) span costs 15 points from 300, floor 150.
fn fuzzy(name: &Folded, query: &Folded) -> Option<i32> {
    let q_len = query.text.chars().count();
    if q_len < 3 || name.text.len() < query.text.len() {
        return None;
    }
    let first = query.text.chars().next()?;
    let mut best_span: Option<usize> = None;
    for (start, c) in name.text.char_indices() {
        if c != first {
            continue;
        }
        let mut wanted = query.text.chars();
        let mut next = wanted.next();
        let mut span = 0;
        for h in name.text[start..].chars() {
            span += 1;
            if Some(h) == next {
                next = wanted.next();
                if next.is_none() {
                    break;
                }
            }
        }
        if next.is_none() && best_span.is_none_or(|b| span < b) {
            best_span = Some(span);
        }
    }
    let span = best_span.filter(|s| *s <= 3 * q_len)?;
    Some((300 - 15 * (span - q_len) as i32).max(150))
}

/// Scores one folded candidate string against the folded query: the best tier it reaches and its base score
/// (exact 1000; prefix 900 − min(50, 2 × extra chars); word prefix 800; initials 700; substring 500; fuzzy 300 − 15 ×
/// skipped, floor 150). `None` for a query without word characters (see `has_word_chars`) or no match.
pub fn score(name: &Folded, query: &Folded) -> Option<(Tier, i32)> {
    let q = query.text.as_str();
    if !has_word_chars(query) {
        return None;
    }
    if name.text == q {
        return Some((Tier::Exact, 1000));
    }
    if name.text.starts_with(q) {
        let extra = name.text.chars().count() - q.chars().count();
        return Some((Tier::Prefix, 900 - (2 * extra).min(50) as i32));
    }
    if words_prefix_in_order(name, query) {
        return Some((Tier::WordPrefix, 800));
    }
    if is_initials(name, query) {
        return Some((Tier::Initials, 700));
    }
    if name.text.contains(q) {
        return Some((Tier::Substring, 500));
    }
    fuzzy(name, query).map(|s| (Tier::Fuzzy, s))
}

#[cfg(test)]
mod tests;

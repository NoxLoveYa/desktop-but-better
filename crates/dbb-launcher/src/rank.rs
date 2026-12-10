//! Ranking of the catalog for a query: tiers, kind bonuses, usage, learned picks (§4.1).

use std::cmp::Ordering;

use crate::actions;
use crate::catalog::{Entry, Folded, Kind};
use crate::fold::is_separator;
use crate::matcher::{self, KEYWORD_PENALTY};
use crate::usage::{Usage, MAX_QUERY_CHARS};

/// Added when this exact query last led to the entry.
pub const LEARNED_BONUS: i32 = 300;
/// Taken from names that start with "uninstall".
pub const UNINSTALLER_PENALTY: i32 = 200;
/// The best instant item is a top hit from this score up.
pub const TOP_HIT_MIN: i32 = 500;

/// What a kind adds to the score (§4.1): the Settings page wins a tie of equal names against the Control Panel item.
const fn kind_bonus(kind: Kind) -> i32 {
    match kind {
        Kind::App => 30,
        Kind::ControlPanel | Kind::Place => -20,
        Kind::Window => -30,
        Kind::Action => -50,
        // Command rows are not ranked against the catalog.
        Kind::Setting
        | Kind::Recent
        | Kind::File
        | Kind::Calc
        | Kind::Command
        | Kind::Process
        | Kind::Web => 0,
    }
}

/// Folded characters an action needs in the query before it matches ("a" must not find "Update and restart").
/// Separators and whitespace do not count: "a " and " l" are one character.
const ACTION_MIN_QUERY_CHARS: usize = 2;

/// The best score of the name and the keywords (a keyword match loses 150). Actions only count at tier word prefix or
/// better, and only for a query of two or more folded characters that are neither separators nor whitespace.
fn text_score(entry: &Entry, query: &Folded) -> Option<i32> {
    let strong_only = entry.kind == Kind::Action;
    if strong_only
        && query.text.chars().filter(|c| !is_separator(*c)).count() < ACTION_MIN_QUERY_CHARS
    {
        return None;
    }
    let keep = |(tier, score): (matcher::Tier, i32), penalty: i32| {
        (!strong_only || tier.is_strong()).then_some(score - penalty)
    };
    let name = matcher::score(&entry.folded, query).and_then(|m| keep(m, 0));
    let keywords = entry
        .keywords
        .iter()
        .filter_map(|k| matcher::score(k, query).and_then(|m| keep(m, KEYWORD_PENALTY)));
    keywords.chain(name).max()
}

/// Whether the entry may be offered at all right now: the update actions exist only while updates are pending.
fn available(entry: &Entry, updates_pending: bool) -> bool {
    updates_pending || actions::power_of(&entry.key).is_none_or(|p| !actions::is_update(p))
}

fn order(entries: &[Entry], a: &(usize, i32, f64), b: &(usize, i32, f64)) -> Ordering {
    let (ea, eb) = (&entries[a.0], &entries[b.0]);
    b.1.cmp(&a.1)
        .then(b.2.total_cmp(&a.2))
        .then_with(|| ea.name.chars().count().cmp(&eb.name.chars().count()))
        .then_with(|| ea.folded.text.cmp(&eb.folded.text))
        .then_with(|| ea.name.cmp(&eb.name))
        .then(a.0.cmp(&b.0))
}

/// Ranks `entries` for the folded `query`: `out` is cleared and filled with `(index into entries, score)`, best first
/// (ties: higher usage weight, shorter name, then alphabetical). A query of only whitespace and separators gives
/// nothing. `day` is the same day
/// number the usage was recorded with. Update actions are left out unless `updates_pending`.
pub fn rank(
    entries: &[Entry],
    query: &Folded,
    usage: &Usage,
    day: u32,
    updates_pending: bool,
    out: &mut Vec<(usize, i32)>,
) {
    out.clear();
    if !matcher::has_word_chars(query) {
        return;
    }
    let learned = usage
        .learned(&query.text)
        .filter(|_| query.text.chars().count() <= MAX_QUERY_CHARS);
    let mut scored: Vec<(usize, i32, f64)> = Vec::new();
    for (i, e) in entries.iter().enumerate() {
        if !available(e, updates_pending) {
            continue;
        }
        let Some(mut score) = text_score(e, query) else {
            continue;
        };
        score += kind_bonus(e.kind) + usage.bonus(&e.key, day);
        if learned == Some(e.key.as_str()) {
            score += LEARNED_BONUS;
        }
        if e.folded.text.starts_with("uninstall") {
            score -= UNINSTALLER_PENALTY;
        }
        scored.push((i, score, usage.weight(&e.key, day)));
    }
    scored.sort_by(|a, b| order(entries, a, b));
    out.extend(scored.into_iter().map(|(i, s, _)| (i, s)));
}

#[cfg(test)]
mod tests;

//! Open windows in the search: title folding, ranking, the row's second text and the top-hit rule
//! (`docs/launcher-extras.md` §2.2, §2.3).

use crate::catalog::{Entry, Folded, Kind, WinItem};
use crate::fold::{fold, is_mark, is_separator};
use crate::matcher::{self, Tier, KEYWORD_PENALTY};
use crate::rank::TOP_HIT_MIN;

/// Rows of the Windows section (the top-hit window excluded).
pub const MAX_WINDOWS: usize = 4;
/// Folded characters, separators not counted, a query needs before windows match ("d" stays an app search).
pub const MIN_QUERY_CHARS: usize = 2;
/// What a window's score loses against an app's.
pub const WINDOW_BONUS: i32 = -30;

/// Folds a window title: every character that is not a letter, a digit or a combining mark becomes a space (runs of
/// them one space), then `fold::fold`. "#general | Server - Discord" has the words "general", "server", "discord".
pub fn fold_title(title: &str) -> Folded {
    let mut spaced = String::with_capacity(title.len());
    for c in title.chars() {
        if c.is_alphanumeric() || is_mark(c) {
            spaced.push(c);
        } else if !spaced.is_empty() && !spaced.ends_with(' ') {
            spaced.push(' ');
        }
    }
    fold(spaced.trim_end())
}

/// Whether the query is long enough for windows to take part at all, in the Windows section and in the top-hit rule:
/// two or more characters that are not separators ("d" stays an app search).
pub fn applies(query: &Folded) -> bool {
    fold_title(&query.text)
        .text
        .chars()
        .filter(|c| !is_separator(*c))
        .count()
        >= MIN_QUERY_CHARS
}

/// The key of a window's row (`win:<hwnd decimal>`); never recorded in the usage history.
pub fn key(hwnd: i64) -> String {
    format!("win:{hwnd}")
}

/// The best score of the title and the app name (a keyword match loses 150), no fuzzy tier, plus the kind bonus.
fn window_score(window: &WinItem, query: &Folded) -> Option<i32> {
    let usable = |m: (Tier, i32), penalty: i32| (m.0 != Tier::Fuzzy).then_some(m.1 - penalty);
    let title = matcher::score(&fold_title(&window.title), query).and_then(|m| usable(m, 0));
    let app = matcher::score(&fold(&window.app), query).and_then(|m| usable(m, KEYWORD_PENALTY));
    title.max(app).map(|s| s + WINDOW_BONUS)
}

/// Ranks `windows` (in the model's order, most recently active first) for the folded `query`: `(index, score)`, best
/// first (ties: the more recently active window, then the shorter title). A query with fewer than two characters that
/// are not separators gives nothing.
pub fn rank_windows(windows: &[WinItem], query: &Folded) -> Vec<(usize, i32)> {
    if !applies(query) {
        return Vec::new();
    }
    let query = fold_title(&query.text);
    let mut scored: Vec<(usize, i32)> = windows
        .iter()
        .enumerate()
        .filter_map(|(i, w)| Some((i, window_score(w, &query)?)))
        .collect();
    scored.sort_by(|a, b| {
        b.1.cmp(&a.1).then(a.0.cmp(&b.0)).then_with(|| {
            windows[a.0]
                .title
                .chars()
                .count()
                .cmp(&windows[b.0].title.chars().count())
        })
    });
    scored
}

/// The second text of a window row: `App · Monitor 2 · Minimised · Administrator`, the parts that apply.
pub fn detail(window: &WinItem) -> String {
    let parts = [
        (!window.app.is_empty()).then_some(window.app.as_str()),
        (!window.place.is_empty()).then_some(window.place.as_str()),
        window.minimized.then_some("Minimised"),
        window.elevated.then_some("Administrator"),
    ];
    parts
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" \u{b7} ")
}

/// The top hit of the list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Top {
    /// An index into the catalog entries.
    Entry(usize),
    /// An index into the windows. `via_app` when it stands for the app entry that won (its pick is recorded under the
    /// app's key, never the window's).
    Window { index: usize, via_app: bool },
}

/// The top hit (§2.2): the best of the best catalog item and the best window when its score is at least 500 (a tie goes
/// to the catalog item); an app entry with an open window gives its most recently active window instead.
/// `ranked` is `rank::rank`'s output, `ranked_windows` is `rank_windows`'s; `windows` is the list both indexed.
pub fn top_hit(
    ranked: &[(usize, i32)],
    entries: &[Entry],
    windows: &[WinItem],
    ranked_windows: &[(usize, i32)],
) -> Option<Top> {
    let entry = ranked.first().map(|(i, s)| (Top::Entry(*i), *s));
    let window = ranked_windows.first().map(|(i, s)| {
        (
            Top::Window {
                index: *i,
                via_app: false,
            },
            *s,
        )
    });
    let (top, score) = match (entry, window) {
        (Some(e), Some(w)) if w.1 > e.1 => w,
        (Some(e), _) => e,
        (None, Some(w)) => w,
        (None, None) => return None,
    };
    if score < TOP_HIT_MIN {
        return None;
    }
    let Top::Entry(i) = top else {
        return Some(top);
    };
    let entry = &entries[i];
    if entry.kind != Kind::App {
        return Some(top);
    }
    let latest = windows
        .iter()
        .position(|w| w.app_key.as_deref() == Some(entry.key.as_str()));
    Some(latest.map_or(top, |index| Top::Window {
        index,
        via_app: true,
    }))
}

/// The Windows section: the ranked windows in order, the top-hit window left out, at most 4.
pub fn section(ranked_windows: &[(usize, i32)], top: Option<Top>) -> Vec<usize> {
    let shown = match top {
        Some(Top::Window { index, .. }) => Some(index),
        _ => None,
    };
    ranked_windows
        .iter()
        .map(|(i, _)| *i)
        .filter(|i| Some(*i) != shown)
        .take(MAX_WINDOWS)
        .collect()
}

#[cfg(test)]
mod tests;

//! The mode a raw query puts the launcher in: search, run (`>`), kill (`kill `), web (`?`) or calculator (`=`)
//! (`docs/launcher-extras.md` §3.1).

/// What the raw query asks for, with the argument after the prefix.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode<'a> {
    /// The normal search over the whole query.
    Search,
    /// `>`: the line as typed, trimmed at the start only (a space typed after a program name matters).
    Run(&'a str),
    /// `kill `: the text after the word, trimmed.
    Kill(&'a str),
    /// `?`: the text to search for, trimmed.
    Web(&'a str),
    /// `=`: the expression, trimmed.
    Calc(&'a str),
}

/// The word that starts the kill mode.
const KILL_WORD: &str = "kill";

/// The `kill` word followed by a space or a tab: the rest of the query.
fn after_kill(raw: &str) -> Option<&str> {
    let word = raw.get(..KILL_WORD.len())?;
    if !word.eq_ignore_ascii_case(KILL_WORD) {
        return None;
    }
    raw[KILL_WORD.len()..]
        .strip_prefix([' ', '\t'])
        .map(str::trim)
}

/// Picks the mode of `raw` (§3.1). Only the very first character counts, so a leading space makes a search; the
/// full-width forms an IME types count as their ASCII ones. With `commands_on` false every query is a search.
pub fn parse(raw: &str, commands_on: bool) -> Mode<'_> {
    if !commands_on {
        return Mode::Search;
    }
    let mut chars = raw.chars();
    let rest = chars.as_str();
    let Some(first) = chars.next() else {
        return Mode::Search;
    };
    let rest = &rest[first.len_utf8()..];
    match first {
        '>' | '\u{FF1E}' => Mode::Run(rest.trim_start()),
        '?' | '\u{FF1F}' => Mode::Web(rest.trim()),
        '=' | '\u{FF1D}' => Mode::Calc(rest.trim()),
        _ => after_kill(raw).map_or(Mode::Search, Mode::Kill),
    }
}

#[cfg(test)]
mod tests;

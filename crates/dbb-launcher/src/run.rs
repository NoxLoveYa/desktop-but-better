//! The `>` run mode: Win+R's split of a line and the completion rows (`docs/launcher-extras.md` §3.2).

use crate::fold::fold;

/// Completion rows under the run row.
pub const MAX_COMPLETIONS: usize = 6;
/// Of them, history lines.
pub const MAX_HISTORY: usize = 3;
/// Of them, program names.
pub const MAX_PROGRAMS: usize = 3;

/// A line split into what `ShellExecuteExW` gets as file and parameters.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Split {
    pub file: String,
    pub args: String,
}

/// Whether `s` starts with `scheme:` of two or more letters, digits, `+`, `-` or `.` (a drive letter is not one).
fn has_scheme(s: &str) -> bool {
    let Some((scheme, _)) = s.split_once(':') else {
        return false;
    };
    scheme.chars().count() >= 2
        && scheme.starts_with(|c: char| c.is_ascii_alphabetic())
        && scheme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
}

/// Splits `line` as Win+R does (§3.2.1, after the environment variables were expanded). `exists` tells whether a path
/// names a file or a folder. `None` for an empty line or an empty quoted file.
pub fn split(line: &str, exists: impl Fn(&str) -> bool) -> Option<Split> {
    let line = line.trim();
    if line.is_empty() {
        return None;
    }
    let whole = |file: &str| Split {
        file: file.to_owned(),
        args: String::new(),
    };
    if let Some(quoted) = line.strip_prefix('"') {
        let (file, args) = quoted.split_once('"').unwrap_or((quoted, ""));
        return (!file.is_empty()).then(|| Split {
            file: file.to_owned(),
            args: args.trim().to_owned(),
        });
    }
    if exists(line) || has_scheme(line) {
        return Some(whole(line));
    }
    let (file, args) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
    Some(Split {
        file: file.to_owned(),
        args: args.trim().to_owned(),
    })
}

/// The program names of the PATH and App Paths (without extension), folded once; cheap to scan by prefix.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RunWords {
    /// `(name, folded name)`, shortest first, then alphabetical.
    words: Vec<(String, String)>,
}

impl RunWords {
    /// Deduplicates the names case-insensitively (one spelling stays) and folds them. Empty names are dropped.
    pub fn new(names: impl IntoIterator<Item = String>) -> Self {
        let mut words: Vec<(String, String)> = names
            .into_iter()
            .filter(|n| !n.trim().is_empty())
            .map(|n| {
                let folded = fold(&n).text;
                (n, folded)
            })
            .collect();
        words.sort_by(|a, b| {
            a.1.chars()
                .count()
                .cmp(&b.1.chars().count())
                .then_with(|| a.1.cmp(&b.1))
                .then_with(|| a.0.cmp(&b.0))
        });
        words.dedup_by(|b, a| a.1 == b.1);
        Self { words }
    }

    /// How many names there are.
    pub fn len(&self) -> usize {
        self.words.len()
    }

    pub fn is_empty(&self) -> bool {
        self.words.is_empty()
    }

    /// Up to `max` names that start with `typed` (case-insensitive), shortest first.
    pub fn starting_with(&self, typed: &str, max: usize) -> Vec<&str> {
        let typed = fold(typed).text;
        if typed.is_empty() {
            return Vec::new();
        }
        self.words
            .iter()
            .filter(|(_, folded)| folded.starts_with(&typed))
            .take(max)
            .map(|(name, _)| name.as_str())
            .collect()
    }
}

/// One completion row of the run mode.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Completion {
    /// A line of the history; `index` counts from the oldest (key `run:h:<index>`).
    History { index: usize, line: String },
    /// A program name (key `run:p:<name>`).
    Program(String),
}

impl Completion {
    /// What Enter runs.
    pub fn text(&self) -> &str {
        match self {
            Completion::History { line, .. } => line,
            Completion::Program(name) => name,
        }
    }

    /// What Tab puts after the `>`: a program name (quoted when it has whitespace) gets a space so its arguments can
    /// follow.
    pub fn tab_text(&self) -> String {
        match self {
            Completion::History { line, .. } => line.clone(),
            Completion::Program(name) => format!("{} ", quote_program(name)),
        }
    }
}

/// A program name as a typed line: in quotes when it holds whitespace, so [`split`] keeps it whole instead of running
/// its first word with the rest as arguments.
pub fn quote_program(name: &str) -> String {
    if name.contains(char::is_whitespace) {
        format!("\"{name}\"")
    } else {
        name.to_owned()
    }
}

/// The history lines that start with `typed` (all when `typed` is empty), newest first. `history` is oldest first.
fn history_matches(history: &[String], typed: &str, max: usize) -> Vec<Completion> {
    let typed = typed.to_lowercase();
    history
        .iter()
        .enumerate()
        .rev()
        .filter(|(_, line)| line.to_lowercase().starts_with(&typed))
        .take(max)
        .map(|(index, line)| Completion::History {
            index,
            line: line.clone(),
        })
        .collect()
}

/// The completion rows for the typed line (§3.2): up to 3 history lines that start with it, newest first, then up to 3
/// program names while no space was typed; at most 6. An empty line gives the 6 newest history lines.
pub fn completions(typed: &str, history: &[String], words: &RunWords) -> Vec<Completion> {
    let typed = typed.trim_start();
    if typed.is_empty() {
        return history_matches(history, "", MAX_COMPLETIONS);
    }
    let mut out = history_matches(history, typed, MAX_HISTORY);
    if !typed.contains(char::is_whitespace) {
        let known: Vec<String> = out.iter().map(|c| c.text().to_lowercase()).collect();
        let programs = words
            .starting_with(typed, MAX_PROGRAMS + known.len())
            .into_iter()
            .filter(|p| !known.contains(&p.to_lowercase()))
            .take(MAX_PROGRAMS);
        out.extend(programs.map(|p| Completion::Program(p.to_owned())));
    }
    out.truncate(MAX_COMPLETIONS);
    out
}

#[cfg(test)]
mod tests;

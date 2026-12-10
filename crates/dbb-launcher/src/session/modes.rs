//! The command modes (`>`, `kill `, `?`, `=`): which mode a query is in, what entering it asks of the shell, the
//! rows each one shows and its note (`docs/launcher-extras.md` §3).

use crate::catalog::{Kind, ProcItem};
use crate::intent::{Intent, Need, Target};
use crate::prefix::{self, Mode};
use crate::procs;
use crate::results::entry_row;
use crate::run::{self, Completion, RunWords};
use crate::view::{Note, Row, Section};
use crate::web;

use super::rows::{calc_row, decimal};
use super::Session;

/// Apps the kill mode offers under its program rows (§3.1: "kill it" still reaches "Kill It With Fire").
const KILL_APP_ROWS: usize = 2;
/// The key of the run row; its completions are `run:h:<n>` (history) and `run:p:<name>` (a program name).
pub(super) const RUN_KEY: &str = "run:";
/// The key of the web search row.
pub(super) const WEB_KEY: &str = "web:";
/// The second text of the run row.
const RUN_DETAIL: &str = "Command \u{b7} Ctrl+Shift+Enter as administrator";

/// The mode of a query without its text, to tell entering a mode from typing inside it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum ModeKind {
    #[default]
    Search,
    Run,
    Kill,
    Web,
    Calc,
}

impl ModeKind {
    fn of(mode: &Mode) -> Self {
        match mode {
            Mode::Search => ModeKind::Search,
            Mode::Run(_) => ModeKind::Run,
            Mode::Kill(_) => ModeKind::Kill,
            Mode::Web(_) => ModeKind::Web,
            Mode::Calc(_) => ModeKind::Calc,
        }
    }
}

fn process_row(item: &ProcItem, decimal: char) -> Row {
    Row {
        section: Section::Processes,
        key: item.key.clone(),
        kind: Kind::Process,
        title: item.name.clone(),
        detail: procs::detail(item, decimal),
        icon: item.path.clone().map(Target::Path),
        armed: false,
    }
}

fn completion_row(completion: &Completion) -> Row {
    let (key, detail) = match completion {
        Completion::History { index, .. } => (format!("run:h:{index}"), "History"),
        Completion::Program(name) => (format!("run:p:{name}"), "Program"),
    };
    Row {
        section: Section::Run,
        key,
        kind: Kind::Command,
        title: completion.text().to_owned(),
        detail: detail.to_owned(),
        icon: None,
        armed: false,
    }
}

impl Session {
    /// The mode of the field's text (every query is a search while `launcher.commands` is off).
    pub(super) fn mode(&self) -> Mode<'_> {
        prefix::parse(self.field.text(), self.facts.commands)
    }

    /// Entering a mode asks the shell for its data, once per entry: the kill mode for the running programs (the old
    /// list goes, so no stale row can be ended), the run mode for the program names. The run mode asks even when the
    /// session holds names: the shell hands over its cached list at every open, and only its cache knows the list's
    /// age (it reads again after ten minutes, never while one is on its way).
    pub(super) fn enter_mode(&mut self) {
        let now = ModeKind::of(&self.mode());
        if now == self.mode_kind {
            return;
        }
        self.mode_kind = now;
        match now {
            ModeKind::Kill => {
                self.procs = None;
                self.pending.push(Intent::Need(Need::Processes));
            }
            ModeKind::Run => {
                self.pending.push(Intent::Need(Need::RunWords));
            }
            _ => {}
        }
    }

    /// Whether the query selects nothing by itself, so Enter does nothing until the user moves to a row (§3.7 rule 1):
    /// a bare `>`, `?` or `kill `, a kill argument of one character, and a kill list without a program row.
    pub(super) fn no_default(&self) -> bool {
        match self.mode() {
            Mode::Run(arg) => arg.trim().is_empty(),
            Mode::Web(arg) => arg.is_empty(),
            Mode::Kill(arg) => !procs::selects_first(arg) || self.kill_rows.is_empty(),
            Mode::Search | Mode::Calc(_) => false,
        }
    }

    /// The run mode's rows: the run row for a typed line, then the completions (history lines, program names).
    pub(super) fn run_rows(&self, arg: &str) -> Vec<Row> {
        let none = RunWords::default();
        let words = self.run_words.as_deref().unwrap_or(&none);
        let mut rows = Vec::new();
        if !arg.trim().is_empty() {
            rows.push(Row {
                section: Section::Run,
                key: RUN_KEY.to_owned(),
                kind: Kind::Command,
                title: format!("Run {}", arg.trim_end()),
                detail: RUN_DETAIL.to_owned(),
                icon: None,
                armed: false,
            });
        }
        let found = run::completions(arg, self.usage.runs(), words);
        rows.extend(found.iter().map(completion_row));
        rows
    }

    /// The kill mode's rows: the programs, then at most two apps whose name starts with the whole query.
    pub(super) fn kill_mode_rows(&self, arg: &str) -> Vec<Row> {
        let decimal = decimal(self.facts.decimal);
        let mut rows: Vec<Row> = self
            .kill_rows
            .iter()
            .map(|p| process_row(p, decimal))
            .collect();
        if !arg.is_empty() {
            let query = self.folded.text.as_str();
            let apps = self
                .ranked
                .iter()
                .map(|(i, _)| &self.catalog.entries[*i])
                .filter(|e| e.kind == Kind::App && e.folded.text.starts_with(query))
                .take(KILL_APP_ROWS);
            rows.extend(apps.map(|e| entry_row(e, Section::Apps)));
        }
        rows
    }

    /// The web mode's row for the typed text.
    pub(super) fn web_rows(&self, arg: &str) -> Vec<Row> {
        if arg.is_empty() {
            return Vec::new();
        }
        let engine = web::name(self.facts.engine);
        vec![Row {
            section: Section::Web,
            key: WEB_KEY.to_owned(),
            kind: Kind::Web,
            title: format!("Search {engine} for \u{201c}{arg}\u{201d}"),
            detail: "Opens in your browser".to_owned(),
            icon: None,
            armed: false,
        }]
    }

    /// The rows of a non-empty query by mode.
    pub(super) fn mode_rows(&self) -> Vec<Row> {
        match self.mode() {
            Mode::Search => Vec::new(),
            Mode::Run(arg) => self.run_rows(arg),
            Mode::Kill(arg) => self.kill_mode_rows(arg),
            Mode::Web(arg) => self.web_rows(arg),
            Mode::Calc(_) => self.answer.iter().map(calc_row).collect(),
        }
    }

    /// The program row of `key` among the kill mode's rows.
    pub(super) fn proc_item(&self, key: &str) -> Option<&ProcItem> {
        self.kill_rows.iter().find(|p| p.key == key)
    }

    /// The note of the mode (§3.6); an action's own note ([`Session::transient`](super::Session)) comes first.
    pub(super) fn mode_note(&self) -> Option<Note> {
        if self.field.is_empty() {
            return self.facts.commands.then_some(Note::Prefixes);
        }
        match self.mode() {
            Mode::Search => self
                .field
                .text()
                .eq_ignore_ascii_case("kill")
                .then_some(Note::KillWord)
                .filter(|_| self.facts.commands),
            Mode::Run(arg) => arg.trim().is_empty().then_some(Note::Run),
            Mode::Kill(_) if self.procs.is_none() => Some(Note::ReadingProcesses),
            Mode::Kill(arg) => arg.is_empty().then_some(Note::Kill),
            Mode::Web(arg) => arg.is_empty().then_some(Note::Web(self.facts.engine)),
            Mode::Calc(_) => self.answer.is_none().then_some(Note::Calc),
        }
    }
}

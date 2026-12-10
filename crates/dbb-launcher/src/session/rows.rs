//! The query to the rows: ranking, the calculator row, the sections, the empty state, and the `View` sync.

use crate::actions;
use crate::calc::{self, Answer};
use crate::catalog::Kind;
use crate::fold::fold;
use crate::index_sql;
use crate::intent::Target;
use crate::nav::GRID_MAX;
use crate::prefix::{self, Mode};
use crate::procs;
use crate::rank::rank;
use crate::results::{self, Windows, MAX_FILES};
use crate::view::{Focus, Hint, Row, Section};
use crate::windows;

use super::{Session, CALC_KEY, RECENT_SHOWN};

/// The decimal separator `calc` is given: the user's, `.` when the facts hold none.
pub(super) fn decimal(c: char) -> char {
    if c == ',' {
        ','
    } else {
        '.'
    }
}

pub(super) fn calc_row(a: &Answer) -> Row {
    Row {
        section: Section::Calc,
        key: CALC_KEY.to_owned(),
        kind: Kind::Calc,
        title: a.text.clone(),
        detail: a.detail.clone(),
        icon: None,
        armed: false,
    }
}

impl Session {
    /// The mode, the folded query, the ranking and the calculator answer for the current text. Each mode ranks only
    /// what it shows: search the catalog and the windows, the kill mode the programs (and the apps of its second
    /// chance), the others nothing.
    pub(super) fn rank_query(&mut self) {
        self.enter_mode();
        self.ranked.clear();
        self.ranked_windows.clear();
        self.kill_rows.clear();
        self.answer = None;
        self.folded = Default::default();
        if self.field.is_empty() {
            return;
        }
        let text = self.field.text();
        let mode = prefix::parse(text, self.facts.commands);
        if matches!(mode, Mode::Search | Mode::Kill(_)) {
            self.folded = fold(&self.decomp.apply(text));
            rank(
                &self.catalog.entries,
                &self.folded,
                &self.usage,
                self.facts.now_day,
                self.facts.updates_pending,
                &mut self.ranked,
            );
        }
        let dec = decimal(self.facts.decimal);
        match mode {
            Mode::Search => {
                if self.facts.windows {
                    self.ranked_windows = windows::rank_windows(&self.windows, &self.folded);
                }
                self.answer = calc::evaluate(text, dec);
            }
            Mode::Calc(arg) => self.answer = calc::evaluate_forced(arg, dec),
            Mode::Kill(arg) => {
                if let Some(items) = &self.procs {
                    self.kill_rows = procs::rank(items, arg);
                }
            }
            Mode::Run(_) | Mode::Web(_) => {}
        }
    }

    /// The windows the search ranks: none while `launcher.windows` is off or the query is one character (no
    /// section and no top-hit rule).
    pub(super) fn win_view(&self) -> Windows<'_> {
        if self.facts.windows && windows::applies(&self.folded) {
            Windows {
                items: &self.windows,
                ranked: &self.ranked_windows,
            }
        } else {
            Windows::default()
        }
    }

    /// The text changed: new ranking, no files until the next request, and the selection starts over.
    pub(super) fn query_changed(&mut self) {
        self.rank_query();
        self.files.reset();
        self.schedule_files();
        self.rebuild(true);
    }

    /// Asks for the files of the current text, due `FILES_DEBOUNCE_MS` after the last clock (file search on and the
    /// text has a word the index can search).
    pub(super) fn schedule_files(&mut self) {
        // Only the search looks for files: `>`, `?` and `=` cannot start a file name, `kill ` is a program search.
        if !self.facts.file_search || !matches!(self.mode(), Mode::Search) {
            return;
        }
        let words: Vec<&str> = self.field.text().split_whitespace().collect();
        if let Some(sql) = index_sql::build(&words, MAX_FILES as u32) {
            self.files.schedule(sql, self.now_ms);
        }
    }

    /// Builds the rows again. `reset`: the query changed, the selection goes to its initial place and the list to its
    /// top. Otherwise rows arrived or left while the query stayed (`Nav::rows_changed`): the selection and the
    /// arming stay on their row.
    pub(super) fn rebuild(&mut self, reset: bool) {
        let was_armed = self.nav.armed_row(&self.rows).is_some();
        let selected_process = self.selected_process_key();
        self.nav.set_default_selection(!self.no_default());
        self.rows = self.build_rows();
        let empty = self.field.is_empty();
        if reset {
            self.nav.reset(&self.rows, self.pins.len(), empty);
            self.select_initial();
            self.first_row = 0;
            return;
        }
        let was_field = self.nav.focus() == Some(Focus::Field);
        self.nav.rows_changed(&self.rows, self.pins.len());
        if was_field {
            self.select_initial();
        }
        if was_armed && self.nav.armed_row(&self.rows).is_none() {
            self.armed_row_lost();
        } else if selected_process.is_some_and(|k| self.rows.iter().all(|r| r.key != k)) {
            // The selected program left with a new listing: an Enter on its way must not arm the row that took
            // its place.
            self.ignore_enter = true;
        }
    }

    /// The key of the selected row when it is a program of the kill mode.
    fn selected_process_key(&self) -> Option<String> {
        let Some(Focus::Row(i)) = self.nav.focus() else {
            return None;
        };
        self.rows
            .get(i)
            .filter(|r| r.kind == Kind::Process)
            .map(|r| r.key.clone())
    }

    /// A late change removed the armed row: the selection would otherwise land on whatever took its index, and an
    /// Enter pressed a moment later could act on it. It goes to the top hit (row 0 with an empty query), and the next
    /// Enter is ignored.
    fn armed_row_lost(&mut self) {
        self.ignore_enter = true;
        if self.field.is_empty() {
            if !self.rows.is_empty() {
                self.nav.select(Focus::Row(0));
            }
        } else {
            self.select_initial();
        }
    }

    /// The top hit, else the calculator row, else the first row; nothing for an empty query, no rows, or a mode that
    /// selects nothing by itself (`no_default`).
    fn select_initial(&mut self) {
        if self.field.is_empty() || self.no_default() {
            return;
        }
        let at = |s: Section| self.rows.iter().position(|r| r.section == s);
        let first = (!self.rows.is_empty()).then_some(0);
        if let Some(i) = at(Section::TopHit).or(at(Section::Calc)).or(first) {
            self.nav.select(Focus::Row(i));
        }
    }

    fn build_rows(&self) -> Vec<Row> {
        let mut rows = Vec::new();
        if self.field.is_empty() {
            // The refusal row only shows with nothing typed: with a query it would be the default selection.
            rows.extend(self.refusal.iter().map(|r| r.row()));
            rows.extend(self.recent_rows());
        } else if matches!(self.mode(), Mode::Search) {
            let calc = self.answer.as_ref().map(calc_row);
            rows.extend(results::sections(
                &self.ranked,
                &self.catalog.entries,
                calc,
                self.win_view(),
                self.files.hits(),
            ));
        } else {
            rows.extend(self.mode_rows());
        }
        rows
    }

    fn recent_rows(&self) -> Vec<Row> {
        if !self.facts.recent {
            return Vec::new();
        }
        let docs = self.recent.iter().take(RECENT_SHOWN);
        docs.map(|d| Row {
            section: Section::Recent,
            key: format!("file:{}", d.path),
            kind: Kind::Recent,
            title: d.name.clone(),
            detail: d.folder.clone(),
            icon: Some(Target::Path(d.path.clone())),
            armed: false,
        })
        .collect()
    }

    /// The text of the empty state or of a list that is not (yet) there.
    fn hint(&self) -> Option<Hint> {
        if self.field.is_empty() {
            return self.pins.is_empty().then_some(Hint::NoPins);
        }
        match self.mode() {
            Mode::Search if !self.facts.apps_loaded => Some(Hint::LoadingApps),
            Mode::Search if self.rows.is_empty() && !self.files.waiting() => Some(Hint::NoResults),
            Mode::Kill(arg) if self.procs.is_some() && !arg.is_empty() && self.rows.is_empty() => {
                Some(Hint::NoResults)
            }
            _ => None,
        }
    }

    /// Brings `view` up to date with the state (the menu is the menu code's).
    pub(super) fn sync_view(&mut self) {
        let armed = self.nav.armed_row(&self.rows);
        if armed.is_none() {
            self.armed_at = None;
        }
        let mut rows = self.rows.clone();
        if let Some(row) = armed.and_then(|i| rows.get_mut(i)) {
            row.armed = true;
            row.detail = self.armed_text(&row.key).unwrap_or_default();
        }
        let query_empty = self.field.is_empty();
        let hint = self.hint();
        let note = self.transient.clone().or_else(|| self.mode_note());
        let v = &mut self.view;
        v.query = self.field.text().to_owned();
        v.caret = self.field.caret();
        v.anchor = self.field.anchor();
        v.rows = rows;
        v.tiles = if query_empty {
            self.pins.iter().take(GRID_MAX).cloned().collect()
        } else {
            Vec::new()
        };
        v.first_row = self.first_row;
        v.focus = self.nav.focus();
        v.files_pending = self.files.waiting();
        v.updates_pending = self.facts.updates_pending;
        v.hint = hint;
        v.note = note;
    }

    /// The second text of the armed row `key` ("Press Enter again to shut down").
    fn armed_text(&self, key: &str) -> Option<String> {
        if let Some(r) = self.refusal.filter(|r| r.row().key == key) {
            return Some(r.armed_detail());
        }
        if let Some(p) = self.proc_item(key) {
            return Some(
                if p.windows > 0 {
                    "Asked to close. Press Enter again to end it now."
                } else {
                    "Press Enter again to end it. Unsaved work is lost."
                }
                .to_owned(),
            );
        }
        actions::power_of(key).map(|p| actions::armed_text(p).to_owned())
    }
}

//! Acting on the rows of the open windows and of the command modes: Enter, Shift+Enter, Ctrl+Shift+Enter, Ctrl+W and Tab
//! (`docs/launcher-extras.md` §2.4, §3.2 to §3.5, §3.7).
//!
//! Nothing here runs, ends or opens anything but on an explicit Enter or click; a held Enter never reaches it
//! (`Session::key`), a replayed Enter is told apart before it (`Session::replayed_enter`), and a program needs two
//! Enters with the confirm delay between them (`Nav` arms it, `Session::enter_key` keeps the delay).

use crate::catalog::{Kind, WinItem};
use crate::intent::Intent;
use crate::prefix::Mode;
use crate::run;
use crate::view::{Focus, Note, Row, Section};
use crate::web;
use crate::windows::{self, Top};

use super::modes::RUN_KEY;
use super::{Outcome, Session};

/// The keys of the run completions: `run:h:<n>` a history line, `run:p:<name>` a program name.
const HISTORY_KEY: &str = "run:h:";
const PROGRAM_KEY: &str = "run:p:";

/// The line a completion row stands for: a history line as it is, a program name quoted when it has whitespace (it
/// would run as its first word with the rest as arguments otherwise).
pub(super) fn completion_line(row: &Row) -> String {
    if row.key.starts_with(PROGRAM_KEY) {
        run::quote_program(&row.title)
    } else {
        row.title.clone()
    }
}

impl Session {
    /// The window of a `win:<hwnd>` row.
    pub(super) fn window_of(&self, key: &str) -> Option<&WinItem> {
        let hwnd: i64 = key.strip_prefix("win:")?.parse().ok()?;
        self.windows.iter().find(|w| w.hwnd == hwnd)
    }

    /// The row an Enter acts on now.
    pub(super) fn target_row(&self) -> Option<&Row> {
        self.nav
            .enter_row(&self.rows)
            .and_then(|i| self.rows.get(i))
    }

    /// The selected row (not the field's default: Ctrl+W, Tab and Ctrl+Shift+Enter need a real selection).
    fn selected_row(&self) -> Option<&Row> {
        match self.nav.focus() {
            Some(Focus::Row(i)) => self.rows.get(i),
            _ => None,
        }
    }

    /// Enter on a window: switch to it. A top hit that stands for its app records the pick under the app's key (the
    /// window's own key never is recorded).
    pub(super) fn act_window(&self, row: &Row, o: &mut Outcome) {
        let Some(w) = self.window_of(&row.key) else {
            return;
        };
        if row.section == Section::TopHit && self.facts.history {
            let win = self.win_view();
            let top = windows::top_hit(&self.ranked, &self.catalog.entries, win.items, win.ranked);
            if let (Some(Top::Window { via_app: true, .. }), Some(app)) = (top, &w.app_key) {
                o.intents.push(Intent::Picked {
                    query: self.folded.text.clone(),
                    key: app.clone(),
                });
            }
        }
        o.intents.push(Intent::Switch { hwnd: w.hwnd });
        o.close = true;
    }

    /// Shift+Enter on a window: start a new window of its app (nothing when the app is not known).
    pub(super) fn open_new_window(&self, o: &mut Outcome) {
        let Some(row) = self.target_row().filter(|r| r.kind == Kind::Window) else {
            return;
        };
        let app = self
            .window_of(&row.key)
            .and_then(|w| w.app_key.as_deref())
            .and_then(|key| self.entry(key));
        if let Some(entry) = app {
            o.intents = self.open_intents(&entry.key, entry.launch.clone());
            o.close = true;
        }
    }

    /// Ctrl+W on a window: ask it to close, the panel stays open. An elevated window cannot be asked (UIPI): a note.
    pub(super) fn close_selected_window(&mut self, o: &mut Outcome) {
        let Some((hwnd, elevated)) = self
            .selected_row()
            .filter(|r| r.kind == Kind::Window)
            .and_then(|r| self.window_of(&r.key))
            .map(|w| (w.hwnd, w.elevated))
        else {
            return;
        };
        if elevated {
            self.transient = Some(Note::NeedsAdmin);
        } else {
            o.intents.push(Intent::CloseWindow { hwnd });
        }
    }

    /// Enter or Ctrl+Shift+Enter on a `>` row: run the typed line, a history line or a program name.
    pub(super) fn act_command(&self, row: &Row, admin: bool, o: &mut Outcome) {
        let line = if row.key == RUN_KEY {
            match self.mode() {
                Mode::Run(arg) => arg.trim().to_owned(),
                _ => return,
            }
        } else {
            completion_line(row)
        };
        if !line.is_empty() {
            o.intents.push(Intent::Run { line, admin });
            o.close = true;
        }
    }

    /// Enter on the web row: the search URL, built locally.
    pub(super) fn act_web(&self, o: &mut Outcome) {
        if let Mode::Web(arg) = self.mode() {
            if !arg.is_empty() {
                o.intents.push(Intent::OpenUrl {
                    url: web::url(self.facts.engine, arg),
                });
                o.close = true;
            }
        }
    }

    /// The second Enter on a program: end it now. The panel stays open so several can be ended. Only the processes
    /// that are not elevated are ended here; a program that also has elevated ones says so (they need the Windows
    /// prompt of Ctrl+Shift+Enter).
    pub(super) fn act_process(&mut self, row: &Row, o: &mut Outcome) {
        let Some(p) = self.proc_item(&row.key).filter(|p| !p.all_admin()) else {
            return;
        };
        let (procs, mixed) = (p.normal(), p.has_admin());
        o.intents.push(Intent::EndProcesses { procs, force: true });
        if mixed {
            self.transient = Some(Note::EndedMixed);
        }
    }

    /// The first Enter armed a program: a program with windows is asked to close at once (`WM_CLOSE`), so the apps
    /// ask about unsaved work; the second Enter ends it.
    pub(super) fn armed_process(&self, o: &mut Outcome) {
        let Some(row) = self
            .nav
            .armed_row(&self.rows)
            .and_then(|i| self.rows.get(i))
        else {
            return;
        };
        if let Some(p) = self
            .proc_item(&row.key)
            .filter(|p| p.windows > 0 && !p.all_admin())
        {
            o.intents.push(Intent::EndProcesses {
                procs: p.normal(),
                force: false,
            });
        }
    }

    /// Enter or a click on a program whose processes are all elevated: it cannot be asked or ended from here, so it
    /// says so and nothing else happens. `true` when it did. (A program with some elevated processes is handled by
    /// its normal ones; the note comes with the second Enter.)
    pub(super) fn refuse_elevated(&mut self) -> bool {
        let blocked = self
            .target_row()
            .filter(|r| r.kind == Kind::Process)
            .and_then(|r| self.proc_item(&r.key))
            .is_some_and(|p| p.all_admin());
        if blocked {
            self.transient = Some(Note::NeedsAdmin);
        }
        blocked
    }

    /// Ctrl+Enter and Ctrl+Shift+Enter: the files' and apps' keys, plus "run as administrator" on a `>` row and the
    /// Windows prompt that ends an elevated program. A window or the web row has nothing for them.
    pub(super) fn ctrl_enter(&self, shift: bool, o: &mut Outcome) {
        let Some(row) = self.selected_row() else {
            return self.locate(shift, o);
        };
        match row.kind {
            Kind::Command if shift => self.act_command(row, true, o),
            Kind::Process if shift => {
                if let Some(p) = self.proc_item(&row.key).filter(|p| p.has_admin()) {
                    o.intents.push(Intent::EndElevated {
                        procs: p.admin.clone(),
                    });
                    o.close = true;
                }
            }
            Kind::Command | Kind::Process | Kind::Window | Kind::Web => {}
            _ => self.locate(shift, o),
        }
    }

    /// Tab on a completion of the run mode puts its text in the field (`>` and the line, or the program name and a
    /// space) instead of moving to the next section. `true` when it did.
    pub(super) fn tab_complete(&mut self) -> bool {
        let Some(row) = self.selected_row().filter(|r| r.kind == Kind::Command) else {
            return false;
        };
        let text = if row.key.starts_with(HISTORY_KEY) {
            completion_line(row)
        } else if row.key.starts_with(PROGRAM_KEY) {
            format!("{} ", completion_line(row))
        } else {
            return false;
        };
        self.field.clear();
        self.field.paste(&format!(">{text}"));
        self.decomp.learn(self.field.text(), &|c| c.to_string());
        self.query_changed();
        true
    }
}

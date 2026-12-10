//! The data the windows and the command modes need (`set_windows`, `set_procs`, `set_run_words`), the type-ahead's
//! Enter and the two reports of a failure (`docs/launcher-extras.md` §2.1, §3.2.4, §3.3, §3.7).

use std::sync::Arc;

use crate::catalog::{Kind, ProcItem, WinItem};
use crate::run::RunWords;
use crate::view::{Focus, Note};

use super::input::VK_RETURN;
use super::{Outcome, Session};

impl Session {
    /// The open windows changed (the panel opened, or a window came, went, moved or was renamed): the query and the
    /// selection stay on their rows. A list equal to the one held changes nothing. An open menu closes.
    pub fn set_windows(&mut self, windows: Vec<WinItem>) -> Outcome {
        if self.windows == windows {
            return Outcome::default();
        }
        self.run(|s, _| {
            s.close_menu();
            s.windows = windows;
            s.rank_query();
            s.rebuild(false);
        })
    }

    /// The running programs arrived (`procs::group` of the shell's listing), after `Intent::Need(Need::Processes)`
    /// or an end action. The selection and the arming stay on their row; when the selected program left the list the
    /// next Enter is ignored.
    pub fn set_procs(&mut self, procs: Vec<ProcItem>) -> Outcome {
        self.run(|s, _| {
            s.close_menu();
            s.procs = Some(procs);
            s.rank_query();
            s.rebuild(false);
        })
    }

    /// The program names of the run mode's completions arrived (`Intent::Need(Need::RunWords)`).
    pub fn set_run_words(&mut self, words: Arc<RunWords>) -> Outcome {
        self.run(|s, _| {
            s.run_words = Some(words);
            s.rebuild(false);
        })
    }

    /// An Enter the type-ahead replayed (the panel read `REPLAY_TAG` on the key). On a row of a command (`>`, `?`) or a
    /// program, or on a menu of one, it runs, opens and ends nothing: it only shows "Press Enter to run it", and the
    /// user presses Enter again (§3.7 rule 4). On any other row it is an ordinary Enter, so "Win, chr, Enter" typed
    /// fast still starts Chrome.
    pub fn replayed_enter(&mut self, ctrl: bool, shift: bool, now_ms: u64) -> Outcome {
        if self.enter_runs_a_command() {
            return self.run(|s, _| s.transient = Some(Note::PressEnterToRun));
        }
        self.key(VK_RETURN, ctrl, shift, false, now_ms)
    }

    /// Whether an Enter now would act on a command, a program or the web search (through the open menu, or the
    /// selection).
    fn enter_runs_a_command(&self) -> bool {
        let row = match &self.view.menu {
            Some(menu) => match menu.anchor {
                Focus::Row(i) => self.rows.get(i),
                _ => None,
            },
            None => self.target_row(),
        };
        row.is_some_and(|r| matches!(r.kind, Kind::Command | Kind::Process | Kind::Web))
    }

    /// The panel reopens after `>line` failed to start (§3.2.4): the field holds `>line`, the run row is selected
    /// (it runs only on a new Enter) and the note says why. The shell calls it only when the user gave no input since
    /// the Enter.
    pub fn with_run_failure(mut self, line: &str, note: String, now_ms: u64) -> (Self, Outcome) {
        let o = self.run(|s, _| {
            s.at(now_ms);
            s.field.clear();
            s.field.paste(&format!(">{line}"));
            s.decomp.learn(s.field.text(), &|c| c.to_string());
            s.rank_query();
            s.files.reset();
            s.rebuild(true);
            s.transient = Some(Note::RunFailed(note));
        });
        (self, o)
    }

    /// The shell could not end a program, or could not read the list (§8): `text` is the note. The row `key` stays
    /// and its arming ends, so the next attempt asks again from the start.
    pub fn end_failed(&mut self, key: &str, text: String) -> Outcome {
        self.run(|s, _| {
            let armed = s.nav.armed_row(&s.rows).and_then(|i| s.rows.get(i));
            if armed.is_some_and(|r| r.key == key) {
                s.nav.disarm();
            }
            s.transient = Some(Note::EndFailed(text));
        })
    }
}

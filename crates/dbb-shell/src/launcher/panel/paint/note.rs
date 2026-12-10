//! The note line of a command mode (`docs/launcher-extras.md` §3.6): one dim line in the layout's note rectangle, in the
//! section headers' style. It is never selectable, so it has no plate and no focus.

use dbb_launcher::catalog::Kind;
use dbb_launcher::view::{Focus, Note, View};
use dbb_launcher::web;
use dbb_win::text::TextStyle;

use super::metrics::{HEADER_PX, ROW_PAD};
use super::{Cx, Painter, Spot, Surface, T_NOTE};

/// The words of a note. `selected` is the kind of the selected row: "Needs administrator" says what to do about a
/// program, and only says so for a window.
pub(in crate::launcher::panel) fn note_text(note: &Note, selected: Option<Kind>) -> String {
    match note {
        Note::Prefixes => {
            "Type > to run \u{b7} ? to search the web \u{b7} kill to end a program \u{b7} = to calculate"
                .to_owned()
        }
        Note::KillWord => "kill <name> ends a program".to_owned(),
        Note::Run => {
            "Run a program, folder, URL or command line. Ctrl+Shift+Enter runs it as administrator."
                .to_owned()
        }
        Note::Kill => {
            "Type a program's name. Enter asks it to close; Enter again ends it.".to_owned()
        }
        Note::Web(engine) => format!(
            "Type to search the web with {} in your browser",
            web::name(*engine)
        ),
        Note::Calc => "Type an expression, for example =2^10 or =5 km in mi".to_owned(),
        Note::ReadingProcesses => "Reading the running programs\u{2026}".to_owned(),
        Note::NeedsAdmin if selected == Some(Kind::Process) => {
            "Needs administrator: Ctrl+Shift+Enter ends it after a Windows prompt.".to_owned()
        }
        Note::NeedsAdmin => "Needs administrator".to_owned(),
        Note::EndedMixed => {
            "Ended the normal processes. The administrator ones: Ctrl+Shift+Enter, after a Windows prompt."
                .to_owned()
        }
        Note::PressEnterToRun => "Press Enter to run it".to_owned(),
        Note::RunFailed(text) | Note::EndFailed(text) => text.clone(),
    }
}

/// The kind of the selected row, when a row is selected.
fn selected_kind(view: &View) -> Option<Kind> {
    match view.focus {
        Some(Focus::Row(i)) => view.rows.get(i).map(|r| r.kind),
        _ => None,
    }
}

impl Painter {
    /// The note line; clears it when there is none (or no room for it: the layout gives no rectangle).
    pub(super) fn note(&mut self, s: &mut dyn Surface, cx: &Cx) {
        let (Some(note), Some(rect)) = (&cx.view.note, cx.geo.note_rect()) else {
            self.clear_text(s, T_NOTE);
            return;
        };
        let text = note_text(note, selected_kind(cx.view));
        let r = cx.rect(rect);
        let avail = (r.w - 2.0 * cx.px(ROW_PAD) as f32).max(1.0) as u32;
        let style =
            TextStyle::semibold(cx.px(HEADER_PX as i32).max(1) as u32).with_max_width(avail);
        let spot = Spot::left(r.x + cx.px(ROW_PAD) as f32, r.y + r.h / 2.0);
        self.text(s, T_NOTE, &text, style, spot, cx.pal.dim, cx);
    }
}

#[cfg(test)]
mod tests;

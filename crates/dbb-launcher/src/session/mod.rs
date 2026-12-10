//! The panel's whole pure model: query to results to `View`, input to `Intent` (`docs/start-launcher.md` §4, §7, §8).
//!
//! A [`Session`] lives for one panel open. The shell feeds it data (`set_*`), text, keys, mouse and the clock; every
//! call returns an [`Outcome`] (redraw, close, intents, the next timer). Nothing here reads the system or the clock:
//! `now_ms` is the caller's monotonic millisecond clock.
//!
//! Decisions of this module:
//! - The query's folded form needs `nls::decompose`, which is not pure. `text` takes the caller's per-character
//!   `decompose`; [`decomp`] asks it once for each character the query ever held, so a Backspace or a paste needs
//!   no alignment and no second call.
//! - Rows that arrive late (apps, Control Panel items, files, recent, facts) go through `Nav::rows_changed`: the
//!   selection and the arming stay on their row. Only a changed query resets the selection.
//! - The initial selection is the top hit, else the calculator row, else the first row.
//! - File answers carry a generation from a process-wide counter; only the answer to the last request of this session
//!   counts ([`files`]).
//! - A power row's second Enter acts; a held Enter or Esc (auto-repeat) is ignored. A click arms like Enter. A second
//!   click or Enter acts only once the confirm delay has passed since the arming (`min(max(CLICK_CONFIRM_MS,
//!   double-click time + 100 ms), 2 s)`, [`Session::set_double_click_ms`]), so a double-click never acts and neither
//!   does an Enter pressed right as the panel opens.
//! - After the system refused a power action ([`Refusal`]) the session starts with the "... anyway" row selected but
//!   not armed: forcing takes two fresh actions of the user (one arms, a second after the confirm delay forces). That
//!   second one sets [`Outcome::forced_power`] (never an `Intent::Power`, so a plain action can never force). The
//!   row is shown only while the query is empty, so it is never the default selection of a query; with a query the
//!   refusal is only recorded.
//! - When a late change removes the armed row, the selection goes to the top hit (row 0 with an empty query) and the
//!   next Enter is ignored, so it cannot act on whatever took the place.
//! - One timer ([`Timer`]): the files debounce, the files answer's safety net and the arming timeout, whichever is
//!   first.
//! - Open windows and the command modes (`docs/launcher-extras.md`): [`modes`] reads the query's prefix and builds the
//!   rows of `>`, `kill `, `?` and `=`; [`windows`] holds the setters of the data they need and the type-ahead's
//!   Enter; [`cmd`] and [`cmd_menu`] act on the new rows. A command never runs on a replayed Enter
//!   ([`Session::replayed_enter`]), on a held Enter, or before the confirm delay; entering a mode asks the shell for
//!   its data once (`Intent::Need`).

mod act;
mod cmd;
mod cmd_menu;
mod decomp;
mod files;
mod input;
mod menu;
mod modes;
mod refusal;
mod rows;
mod windows;

#[cfg(test)]
mod tests;

use std::sync::Arc;

use crate::calc::Answer;
use crate::catalog::{Catalog, Doc, Facts, Folded, ProcItem, Tile, WinItem};
use crate::field::Field;
use crate::intent::{Intent, Power};
use crate::layout::{self, RectI};
use crate::nav::{Nav, ARM_MS};
use crate::run::RunWords;
use crate::usage::Usage;
use crate::view::{Focus, Note, Row, View};

use decomp::Decomp;
use files::Files;
use modes::ModeKind;
use refusal::Refused;

pub use refusal::Refusal;

/// The key of the calculator row.
pub const CALC_KEY: &str = "calc";
/// How long a typing pause waits before the files query goes out, in milliseconds (§4.1).
pub const FILES_DEBOUNCE_MS: u64 = 100;
/// How long a files request waits for its answer before the Files section stops being "on its way" (the worker
/// always answers, even with an empty list; this only covers a worker that died or hung). A late answer still counts.
pub const FILES_ANSWER_TIMEOUT_MS: u64 = 5_000;
/// A second click or Enter on an armed row acts only this long after the arming (at least; see
/// [`Session::set_double_click_ms`]): beyond the default double-click time (500 ms), so a double-click arms and never
/// acts.
pub const CLICK_CONFIRM_MS: u64 = 600;
/// The double-click time before the shell tells the session the user's (the system default).
const DEFAULT_DOUBLE_CLICK_MS: u32 = 500;
/// How much longer than the double-click time the confirm delay is.
const CONFIRM_MARGIN_MS: u64 = 100;
/// The longest confirm delay: it must stay well inside the arming window (`ARM_MS`, 3 s), or a very long
/// double-click time would let the arming end before a second Enter may act.
const CONFIRM_MAX_MS: u64 = 2_000;
/// Rows a page key moves before the first layout is known.
const DEFAULT_PAGE: usize = 8;
/// Recent rows shown (§5).
const RECENT_SHOWN: usize = 5;

/// What the shell does with its one timer after a call.
///
/// The timer is one-shot: when it fires (`WM_TIMER`) the shell kills it first, then calls [`Session::timer`] and
/// applies the new value of that call's outcome.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Timer {
    /// Leave the timer as it is (the call took no clock). A timer that fires with nothing due changes nothing.
    #[default]
    Keep,
    /// Call [`Session::timer`] in this many milliseconds (the files debounce, the answer's safety net or the arming
    /// timeout, whichever is first); this replaces a timer that was running.
    Start(u32),
    /// Nothing is due: kill the timer.
    Stop,
}

/// What one call did.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Outcome {
    /// The `View` changed.
    pub redraw: bool,
    /// The panel closes now (after the intents ran).
    pub close: bool,
    /// What the shell does, in order.
    pub intents: Vec<Intent>,
    /// The timer. Every call that takes a clock restates it (`Start` or `Stop`); the others leave it (`Keep`).
    /// Two calls restate it without taking one: `set_files` (an accepted answer ends the safety net) and
    /// `set_facts` (turning `file_search` on during a query starts the debounce); both count from the last clock.
    pub timer_ms: Timer,
    /// The second Enter on an "... anyway" row: run this power action with `SHUTDOWN_FORCE_OTHERS` (L7c's
    /// `PowerAction::*Anyway`). It is never also in `intents`. Stands in for forced variants of `intent::Power`.
    pub forced_power: Option<Power>,
}

/// The panel's state for one open.
#[derive(Debug)]
pub struct Session {
    catalog: Arc<Catalog>,
    pins: Vec<Tile>,
    recent: Vec<Doc>,
    facts: Facts,
    usage: Usage,
    /// The catalog keys pinned to the dock, for the "Pin to dock" / "Unpin from dock" row.
    dock_keys: Vec<String>,
    refusal: Option<Refused>,
    field: Field,
    decomp: Decomp,
    folded: Folded,
    answer: Option<Answer>,
    ranked: Vec<(usize, i32)>,
    /// The open windows, most recently active first (`set_windows`).
    windows: Vec<WinItem>,
    /// `windows::rank_windows` of the query (search mode, window search on).
    ranked_windows: Vec<(usize, i32)>,
    /// The running programs of the kill mode; `None` until the shell's listing arrives.
    procs: Option<Vec<ProcItem>>,
    /// The program rows the kill mode shows now (`procs::rank` of the argument).
    kill_rows: Vec<ProcItem>,
    /// The program names of the run mode's completions; `None` until the shell's read arrives.
    run_words: Option<Arc<RunWords>>,
    /// The mode of the query as of the last ranking: entering one asks the shell for its data.
    mode_kind: ModeKind,
    /// Intents of a call that has no outcome in hand (a mode entry); the frame appends them to the outcome.
    pending: Vec<Intent>,
    /// A note an action set (needs administrator, press Enter to run it, a failure); the next key or text clears it.
    transient: Option<Note>,
    /// The rows as built; `view.rows` is this plus the arming text.
    rows: Vec<Row>,
    files: Files,
    nav: Nav,
    first_row: usize,
    viewport: Option<(RectI, u32)>,
    /// The last clock the caller gave: `timer_ms` counts from it.
    now_ms: u64,
    /// The running call took a clock, so its outcome restates the timer.
    clocked: bool,
    /// When the armed row was armed (the arming ends `ARM_MS` later); `None` when nothing is armed.
    armed_at: Option<u64>,
    /// The user's double-click time, for the confirm delay.
    double_click_ms: u32,
    /// The armed row was removed by a late change: the next Enter is ignored.
    ignore_enter: bool,
    view: View,
}

impl Session {
    /// A panel with nothing typed: the pinned grid, the recent rows and the footer.
    pub fn new(
        catalog: Arc<Catalog>,
        pins: Vec<Tile>,
        recent: Vec<Doc>,
        user: String,
        facts: Facts,
    ) -> Self {
        let mut s = Session {
            catalog,
            pins,
            recent,
            facts,
            usage: Usage::default(),
            dock_keys: Vec::new(),
            refusal: None,
            field: Field::default(),
            decomp: Decomp::default(),
            folded: Folded::default(),
            answer: None,
            ranked: Vec::new(),
            windows: Vec::new(),
            ranked_windows: Vec::new(),
            procs: None,
            kill_rows: Vec::new(),
            run_words: None,
            mode_kind: ModeKind::default(),
            pending: Vec::new(),
            transient: None,
            rows: Vec::new(),
            files: Files::default(),
            nav: Nav::new(refusal::power_of),
            first_row: 0,
            viewport: None,
            now_ms: 0,
            clocked: false,
            armed_at: None,
            double_click_ms: DEFAULT_DOUBLE_CLICK_MS,
            ignore_enter: false,
            view: View {
                user,
                ..View::default()
            },
        };
        s.rebuild(true);
        s.sync_view();
        s
    }

    /// The panel reopens after the system refused `power`: the first row is the "... anyway" twin with the reason,
    /// selected but **not armed**. Forcing signs other users out and loses their unsaved work, so it takes two fresh
    /// actions of the user: one Enter or click arms the row, a second one after the confirm delay forces; an Enter
    /// that was already on its way when the panel opened can never do both. Other actions are ignored (only restart,
    /// shut down and the update rows can be refused for this reason; the session comes back unchanged and the
    /// outcome empty). The row is shown only with an empty query; with a query the refusal is only recorded.
    pub fn with_refusal(mut self, power: Power, refusal: Refusal, now_ms: u64) -> (Self, Outcome) {
        if !refusal::can_refuse(power) {
            return (self, Outcome::default());
        }
        let refused = Refused { power, refusal };
        let o = self.run(|s, _| {
            s.at(now_ms);
            s.refusal = Some(refused);
            s.rebuild(true);
            let key = refused.row().key;
            if let Some(i) = s.rows.iter().position(|r| r.key == key) {
                s.nav.select(Focus::Row(i));
            }
        });
        (self, o)
    }

    /// The catalog changed (apps or Control Panel items arrived): the query and the selection stay. An open menu
    /// closes (its rows may be gone).
    pub fn set_catalog(&mut self, c: Arc<Catalog>) -> Outcome {
        self.run(|s, _| {
            s.close_menu();
            s.catalog = c;
            s.rank_query();
            s.rebuild(false);
        })
    }

    /// The launcher pins changed (a pin, an unpin, a reorder). An open menu closes.
    pub fn set_pins(&mut self, p: Vec<Tile>) -> Outcome {
        self.run(|s, _| {
            s.close_menu();
            s.pins = p;
            s.rebuild(false);
        })
    }

    /// The recent files changed.
    pub fn set_recent(&mut self, r: Vec<Doc>) -> Outcome {
        self.run(|s, _| {
            s.recent = r;
            s.rebuild(false);
        })
    }

    /// The files worker answered. Only the answer to the last request this session made counts; every other
    /// generation (older, or from an earlier panel session) changes nothing. The worker always answers, even with an
    /// empty list: that is what ends the Files section's "on its way". An accepted answer ends the safety net, so the
    /// outcome restates the timer (counted from the last clock) and no wake comes `FILES_ANSWER_TIMEOUT_MS` later.
    pub fn set_files(&mut self, generation: u64, hits: Vec<Doc>) -> Outcome {
        self.run(|s, _| {
            if s.files.accept(generation, hits) {
                s.clocked = true;
                s.rebuild(false);
            }
        })
    }

    /// A fact changed (updates pending, apps loaded, settings, the day). An open menu closes. Turning
    /// `file_search` on during a query asks for the files at once (due `FILES_DEBOUNCE_MS` after the last clock, and
    /// the outcome starts the timer: this is the one call without a clock that may return [`Timer::Start`]); turning
    /// it off drops them. A fact that removes the armed row (`updates_pending` turning false) moves the selection to
    /// the top hit and the next Enter is ignored.
    pub fn set_facts(&mut self, f: Facts) -> Outcome {
        self.run(|s, _| {
            s.close_menu();
            let old = std::mem::replace(&mut s.facts, f);
            if old.file_search && !f.file_search {
                s.files.reset();
            }
            s.rank_query();
            if !old.file_search && f.file_search && !s.field.is_empty() {
                s.files.reset();
                s.schedule_files();
                s.clocked = true;
            }
            s.rebuild(false);
        })
    }

    /// The usage history (loaded, or a pick recorded). Takes effect at the next query; the run history of the `>` mode
    /// is read when its rows are built.
    pub fn set_usage(&mut self, u: &Usage) {
        self.usage = u.clone();
    }

    /// The catalog keys pinned to the dock (`dock.pinned`), for the context menu's dock row.
    pub fn set_dock_keys(&mut self, keys: Vec<String>) {
        self.dock_keys = keys;
    }

    /// The user's double-click time in milliseconds (`GetDoubleClickTime()`): the confirm delay of a second click or
    /// Enter on an armed row is `min(max(CLICK_CONFIRM_MS, ms + 100), 2 s)`: never longer than the 3 s arming window
    /// leaves room for. Defaults to 500, the system default.
    pub fn set_double_click_ms(&mut self, ms: u32) {
        self.double_click_ms = ms;
    }

    /// The work area and DPI of this open: page keys move by the rows that fit, and the selection scrolls into view.
    pub fn set_viewport(&mut self, work: RectI, dpi: u32) {
        self.viewport = Some((work, dpi));
    }

    /// The timer fired (the shell killed it first; see [`Timer`]): ends an arming older than 3 s, gives up waiting for
    /// a files answer after `FILES_ANSWER_TIMEOUT_MS` and sends the files query once the typing pause is over.
    pub fn timer(&mut self, now_ms: u64) -> Outcome {
        self.run(|s, o| {
            s.at(now_ms);
            s.nav.tick(now_ms);
            s.files.expire(now_ms);
            if let Some(intent) = s.files.fire(now_ms) {
                o.intents.push(intent);
            }
        })
    }

    /// What the panel paints. Current after every call that returned.
    pub fn view(&self) -> &View {
        &self.view
    }

    /// The common frame of a call: runs `f`, brings the view up to date and reports what changed.
    fn run(&mut self, f: impl FnOnce(&mut Self, &mut Outcome)) -> Outcome {
        let before = self.view.clone();
        let mut o = Outcome::default();
        f(self, &mut o);
        o.intents.append(&mut self.pending);
        self.sync_view();
        let moved = self.view.focus != before.focus || self.view.query != before.query;
        self.follow(moved);
        o.redraw = self.view != before;
        if std::mem::take(&mut self.clocked) {
            o.timer_ms = self.timer_ms();
        }
        o
    }

    /// The call's clock (the caller's monotonic milliseconds).
    fn at(&mut self, now_ms: u64) {
        self.now_ms = now_ms;
        self.clocked = true;
    }

    /// The timer for the earliest thing due, `Stop` when nothing is.
    fn timer_ms(&self) -> Timer {
        let arm_until = self.armed_at.map(|at| at.saturating_add(ARM_MS));
        let due = [self.files.due(), arm_until].into_iter().flatten().min();
        match due {
            Some(due) => {
                let ms = due
                    .saturating_sub(self.now_ms)
                    .clamp(1, u64::from(u32::MAX));
                Timer::Start(ms as u32)
            }
            None => Timer::Stop,
        }
    }

    /// Scrolls the list so the selected row shows (`to_selection`), else only keeps `first_row` in range.
    fn follow(&mut self, to_selection: bool) {
        let Some((work, dpi)) = self.viewport else {
            return;
        };
        self.view.first_row = self.first_row;
        self.first_row = match self.view.focus {
            Some(Focus::Row(i)) if to_selection => layout::scroll_to(&self.view, work, dpi, i),
            _ => self
                .first_row
                .min(layout::max_first_row(&self.view, work, dpi)),
        };
        self.view.first_row = self.first_row;
    }

    /// The rows one page key moves.
    fn page(&self) -> usize {
        match self.viewport {
            Some((work, dpi)) => layout::layout(&self.view, work, dpi).rows_visible().max(1),
            None => DEFAULT_PAGE,
        }
    }
}

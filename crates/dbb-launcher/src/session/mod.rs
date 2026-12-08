//! The panel's whole pure model: query to results to `View`, input to `Intent` (`docs/start-launcher.md` §4, §7, §8).
//!
//! A [`Session`] lives for one panel open. The shell feeds it data (`set_*`), text, keys, mouse and the clock; every
//! call returns an [`Outcome`] (redraw, close, intents, the next timer). Nothing here reads the system or the clock:
//! `now_ms` is the caller's monotonic millisecond clock.
//!
//! Decisions of this module:
//! - The query's folded form needs `nls::decompose`, which is not pure. `text` takes both forms of what was typed;
//!   [`decomp`] remembers how each character decomposes, so a Backspace needs no second call.
//! - Rows that arrive late (apps, Control Panel items, files, recent, facts) go through `Nav::rows_changed`: the
//!   selection and the arming stay on their row. Only a changed query resets the selection.
//! - The initial selection is the top hit, else the calculator row, else the first row.
//! - File answers carry a generation from a process-wide counter; only the answer to the last request of this session
//!   counts ([`files`]).
//! - A power row's second Enter acts. After the system refused a power action ([`Refusal`]) the session starts with an
//!   armed "... anyway" row; its second Enter sets [`Outcome::forced_power`] (never an `Intent::Power`, so a plain
//!   action can never force).

mod act;
mod decomp;
mod files;
mod input;
mod menu;
mod refusal;
mod rows;

#[cfg(test)]
mod tests;

use std::sync::Arc;

use crate::calc::Answer;
use crate::catalog::{Catalog, Doc, Facts, Folded, Tile};
use crate::field::Field;
use crate::intent::{Intent, Power};
use crate::layout::{self, RectI};
use crate::nav::Nav;
use crate::usage::Usage;
use crate::view::{Focus, Row, View};

use decomp::Decomp;
use files::Files;
use refusal::Refused;

pub use refusal::Refusal;

/// The key of the calculator row.
pub const CALC_KEY: &str = "calc";
/// How long a typing pause waits before the files query goes out, in milliseconds (§4.1).
pub const FILES_DEBOUNCE_MS: u64 = 100;
/// Rows a page key moves before the first layout is known.
const DEFAULT_PAGE: usize = 8;
/// Recent rows shown (§5).
const RECENT_SHOWN: usize = 5;

/// What one call did.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Outcome {
    /// The `View` changed.
    pub redraw: bool,
    /// The panel closes now (after the intents ran).
    pub close: bool,
    /// What the shell does, in order.
    pub intents: Vec<Intent>,
    /// Start the one timer: call [`Session::timer`] in this many milliseconds (the files debounce or the arming
    /// timeout, whichever is first; it replaces the timer that was running). Every call that takes a clock restates
    /// it. `None`: leave the timer as it is (a timer that fires with nothing due changes nothing).
    pub timer_ms: Option<u32>,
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
    arm_until: Option<u64>,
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
            rows: Vec::new(),
            files: Files::default(),
            nav: Nav::new(refusal::power_of),
            first_row: 0,
            viewport: None,
            now_ms: 0,
            clocked: false,
            arm_until: None,
            view: View {
                user,
                ..View::default()
            },
        };
        s.rebuild(true);
        s.sync_view();
        s
    }

    /// The panel reopens after the system refused `power`: the first row is the armed "... anyway" twin with the
    /// reason, its second Enter acts. Other actions are ignored (only restart, shut down and the update rows can be
    /// refused for this reason). `now_ms` starts the 3 s arming.
    pub fn with_refusal(mut self, power: Power, refusal: Refusal, now_ms: u64) -> Self {
        if !refusal::can_refuse(power) {
            return self;
        }
        self.now_ms = now_ms;
        self.refusal = Some(Refused { power, refusal });
        self.rebuild(true);
        self.nav.select(Focus::Row(0));
        self.activate(now_ms, &mut Outcome::default());
        self.sync_view();
        self
    }

    /// The catalog changed (apps or Control Panel items arrived): the query and the selection stay.
    pub fn set_catalog(&mut self, c: Arc<Catalog>) -> Outcome {
        self.run(|s, _| {
            s.catalog = c;
            s.rank_query();
            s.rebuild(false);
        })
    }

    /// The launcher pins changed (a pin, an unpin, a reorder).
    pub fn set_pins(&mut self, p: Vec<Tile>) -> Outcome {
        self.run(|s, _| {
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
    /// generation (older, or from an earlier panel session) changes nothing.
    pub fn set_files(&mut self, generation: u64, hits: Vec<Doc>) -> Outcome {
        self.run(|s, _| {
            if s.files.accept(generation, hits) {
                s.rebuild(false);
            }
        })
    }

    /// A fact changed (updates pending, apps loaded, settings, the day).
    pub fn set_facts(&mut self, f: Facts) -> Outcome {
        self.run(|s, _| {
            let old = std::mem::replace(&mut s.facts, f);
            if old.file_search && !f.file_search {
                s.files.reset();
            }
            s.rank_query();
            s.rebuild(false);
        })
    }

    /// The usage history (loaded, or a pick recorded). Takes effect at the next query.
    pub fn set_usage(&mut self, u: &Usage) {
        self.usage = u.clone();
    }

    /// The catalog keys pinned to the dock (`dock.pinned`), for the context menu's dock row.
    pub fn set_dock_keys(&mut self, keys: Vec<String>) {
        self.dock_keys = keys;
    }

    /// The work area and DPI of this open: page keys move by the rows that fit, and the selection scrolls into view.
    pub fn set_viewport(&mut self, work: RectI, dpi: u32) {
        self.viewport = Some((work, dpi));
    }

    /// The clock: ends an arming older than 3 s and sends the files query once the typing pause is over.
    pub fn timer(&mut self, now_ms: u64) -> Outcome {
        self.run(|s, o| {
            s.at(now_ms);
            s.nav.tick(now_ms);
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

    fn timer_ms(&self) -> Option<u32> {
        let due = [self.files.due(), self.arm_until]
            .into_iter()
            .flatten()
            .min()?;
        let ms = due
            .saturating_sub(self.now_ms)
            .clamp(1, u64::from(u32::MAX));
        Some(ms as u32)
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

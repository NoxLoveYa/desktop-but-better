//! The line between the open panel and the [`Launcher`] the app holds.
//!
//! The panel is a popup content: its events arrive in the popup's window procedure, where the app's state must not be
//! touched (`msgs`). So it never calls the launcher itself. What it wants done (the intents of a pick, a forced power
//! action, "I closed") is left here as [`Work`] and the app is woken with `WM_APP_LAUNCHER_DATA`; the app's turn calls
//! `Launcher::sync_panel`, which runs the work in order ([`drain`]) and hands the launcher's newest data back
//! ([`Data`], taken by `Content::external_changed`). The paste worker leaves its text in the same place.

use std::cell::RefCell;
use std::sync::Arc;

use dbb_launcher::catalog::{Catalog, Doc, Facts, ProcItem, Tile, WinItem};
use dbb_launcher::intent::{Intent, Power};
use dbb_launcher::run::RunWords;

use super::ports::PasteSlot;
use crate::launcher::{AppRequest, Launcher, WM_APP_LAUNCHER_DATA};

/// One thing the panel asks of the launcher, in the order it happened.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Work {
    /// The intents of one session call (a pick, a pin write, a files query, a usage record).
    Intents(Vec<Intent>),
    /// The second Enter on an "... anyway" row.
    Forced(Power),
    /// The panel is gone.
    Closed,
}

/// What the panel shows of the launcher's data.
#[derive(Clone, Debug)]
pub(super) struct Data {
    pub catalog: Arc<Catalog>,
    pub pins: Vec<Tile>,
    pub recent: Vec<Doc>,
    pub files: Option<(u64, Vec<Doc>)>,
    pub facts: Facts,
    pub user: String,
    /// The open windows (`launcher.windows`); empty while off.
    pub windows: Vec<WinItem>,
    /// The running programs of the kill mode, once listed.
    pub procs: Option<Vec<ProcItem>>,
    /// The program names of the run mode's completions, once read.
    pub run_words: Option<Arc<RunWords>>,
}

/// Two optional shared values are the same value (both none, or the same `Arc`).
pub(super) fn same_arc<T>(a: &Option<Arc<T>>, b: &Option<Arc<T>>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => Arc::ptr_eq(a, b),
        (None, None) => true,
        _ => false,
    }
}

impl Data {
    pub(super) fn of(l: &Launcher) -> Self {
        Self {
            catalog: l.catalog(),
            pins: l.pins(),
            recent: l.recent(),
            files: l.files(),
            facts: l.facts(),
            user: l.user(),
            windows: l.fed.windows.clone(),
            procs: l.fed.procs.clone(),
            run_words: l.run_words(),
        }
    }

    /// Nothing the panel shows differs (the catalog and the run words by identity: they are rebuilt, never edited).
    pub(super) fn same(&self, other: &Data) -> bool {
        Arc::ptr_eq(&self.catalog, &other.catalog)
            && self.pins == other.pins
            && self.recent == other.recent
            && self.files == other.files
            && self.facts == other.facts
            && self.user == other.user
            && self.windows == other.windows
            && self.procs == other.procs
            && same_arc(&self.run_words, &other.run_words)
    }
}

/// What the panel calls on the launcher.
pub(super) trait Core {
    fn execute(&mut self, intent: Intent) -> Option<AppRequest>;
    fn execute_anyway(&mut self, power: Power) -> bool;
    fn panel_closed(&mut self);
}

impl Core for Launcher {
    fn execute(&mut self, intent: Intent) -> Option<AppRequest> {
        Launcher::execute(self, intent)
    }

    fn execute_anyway(&mut self, power: Power) -> bool {
        Launcher::execute_anyway(self, power)
    }

    fn panel_closed(&mut self) {
        Launcher::panel_closed(self);
    }
}

/// Runs `work` in order. The requests the intents gave back, oldest first.
pub(super) fn drain(core: &mut dyn Core, work: Vec<Work>) -> Vec<AppRequest> {
    let mut requests = Vec::new();
    for item in work {
        match item {
            Work::Intents(intents) => {
                requests.extend(intents.into_iter().filter_map(|i| core.execute(i)));
            }
            Work::Forced(power) => {
                core.execute_anyway(power);
            }
            Work::Closed => core.panel_closed(),
        }
    }
    requests
}

#[derive(Default)]
struct Link {
    open: bool,
    work: Vec<Work>,
    /// The newest data not taken yet.
    inbox: Option<Data>,
    /// The data the panel was last given (at open, or by `publish`).
    given: Option<Data>,
    paste: PasteSlot,
    /// Where the cursor is when the app saw it on another monitor than the panel's: the panel follows it.
    follow: Option<(i32, i32)>,
    /// What went wrong with the kill mode since the panel last took them: the row key and the note's text.
    failures: Vec<(String, String)>,
}

thread_local! {
    static LINK: RefCell<Link> = RefCell::default();
}

fn with<R>(f: impl FnOnce(&mut Link) -> R) -> R {
    LINK.with_borrow_mut(f)
}

/// The panel is open (from the start of `open` to the end of `Content::closed`). Closed, the link holds nothing of the
/// open that ended: no catalog, no waiting data, no paste (a worker still on its way fills a slot nobody has).
pub(super) fn set_open(open: bool) {
    with(|l| {
        l.open = open;
        if !open {
            l.inbox = None;
            l.given = None;
            l.paste = PasteSlot::default();
            l.follow = None;
            l.failures.clear();
        }
    });
}

/// The kill mode failed (`Session::end_failed`'s row key and text): left for the open panel.
pub(super) fn push_failures(failures: Vec<(String, String)>) {
    with(|l| l.failures.extend(failures));
}

pub(super) fn take_failures() -> Vec<(String, String)> {
    with(|l| std::mem::take(&mut l.failures))
}

/// Failures wait for the panel.
pub(super) fn failures_ready() -> bool {
    with(|l| !l.failures.is_empty())
}

/// The cursor is at `at` (the app found it on another monitor than the panel's, or does not know): the panel follows it
/// at its next [`take_follow`].
pub(super) fn request_follow(at: (i32, i32)) {
    with(|l| l.follow = Some(at));
}

pub(super) fn take_follow() -> Option<(i32, i32)> {
    with(|l| l.follow.take())
}

pub(super) fn is_open() -> bool {
    with(|l| l.open)
}

/// Leaves `work` for the app and wakes it.
pub(super) fn push(work: Work) {
    with(|l| l.work.push(work));
    crate::msgs::post(WM_APP_LAUNCHER_DATA, 0, 0);
}

pub(super) fn take_work() -> Vec<Work> {
    with(|l| std::mem::take(&mut l.work))
}

/// What the panel was built from: later data is only passed on when it differs. A new open also gets a paste slot of
/// its own: a paste still on its way from the open before (or one that arrived after its close) fills the old slot,
/// which nobody reads, and is never typed into this open.
pub(super) fn baseline(data: Data) {
    with(|l| {
        l.inbox = None;
        l.given = Some(data);
        l.paste = PasteSlot::default();
    });
}

/// The launcher's data now. `true` when it differs from what the panel has (and is left for it).
pub(super) fn publish(data: Data) -> bool {
    with(|l| {
        if l.given.as_ref().is_some_and(|g| g.same(&data)) {
            return false;
        }
        l.given = Some(data.clone());
        l.inbox = Some(data);
        true
    })
}

pub(super) fn take_data() -> Option<Data> {
    with(|l| l.inbox.take())
}

/// The slot the paste worker of this open fills.
pub(super) fn paste_slot() -> PasteSlot {
    with(|l| Arc::clone(&l.paste))
}

/// The text the paste worker left, if it did.
pub(super) fn take_paste() -> Option<String> {
    paste_slot().take()
}

/// A paste of this open is waiting for the panel.
pub(super) fn paste_ready() -> bool {
    paste_slot().has_text()
}

#[cfg(test)]
mod tests;
